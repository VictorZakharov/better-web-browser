//! What the page's thread does next: a browser message, or the answer to work it started.
//!
//! Workers and media operations answer from other threads. The page used to look for answers when
//! the browser's timer came round, which passes through the window's thread; while that thread
//! drew a video, each answer waited about 16 ms. A live player hands over one frame of sound of
//! 21 ms for each answer, so playback kept running dry. An answer now wakes the page itself.
use super::*;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

/// How long the tasks that follow an answer may go on before the browser gets a turn.
const ANSWER_SLICE: Duration = Duration::from_millis(4);

pub(super) enum Work {
    Message(Box<BrowserMessage>),
    /// A worker or a media operation has answered.
    Answer,
}

#[derive(Default)]
struct Queue {
    message: Option<Result<BrowserMessage, ProtocolError>>,
    answered: bool,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    arrived: Condvar,
    taken: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until the page has taken the last message. Returns false when the page is gone.
    ///
    /// Reading only one message ahead leaves the others in the pipe. A busy page then slows the
    /// browser's writer down, and the browser can still put an urgent message before them.
    fn wait_until_taken(&self) -> bool {
        let mut queue = self.lock();
        while queue.message.is_some() && !queue.closed {
            queue = self
                .taken
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
        !queue.closed
    }

    fn put(&self, message: Result<BrowserMessage, ProtocolError>) {
        self.lock().message = Some(message);
        self.arrived.notify_one();
    }
}

/// Wakes the page from another thread. Any number of calls before it looks count as one.
#[derive(Clone)]
pub(in crate::renderer_process::child) struct AnswerSignal(Arc<Shared>);

impl AnswerSignal {
    pub(in crate::renderer_process::child) fn notify(&self) {
        self.0.lock().answered = true;
        self.0.arrived.notify_one();
    }
}

pub(super) struct Inbox(Arc<Shared>);

impl Inbox {
    /// `read` blocks for the next browser message. It runs on its own thread until it fails.
    pub(super) fn new(
        mut read: impl FnMut() -> Result<BrowserMessage, ProtocolError> + Send + 'static,
    ) -> Result<Self, String> {
        let shared = Arc::new(Shared::default());
        let sink = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("breeze-browser-messages".into())
            .spawn(move || {
                while sink.wait_until_taken() {
                    let message = read();
                    let failed = message.is_err();
                    sink.put(message);
                    if failed {
                        return;
                    }
                }
            })
            .map_err(|error| format!("start the browser message thread: {error}"))?;
        Ok(Self(shared))
    }

    pub(super) fn signal(&self) -> AnswerSignal {
        AnswerSignal(Arc::clone(&self.0))
    }

    /// Browser messages go first: they carry input, and their turns look at answers too.
    pub(super) fn next(&self) -> Result<Work, ProtocolError> {
        self.wait(true)
    }

    /// Waits for a browser message and leaves an answer for later.
    pub(super) fn next_message(&self) -> Result<BrowserMessage, ProtocolError> {
        loop {
            if let Work::Message(message) = self.wait(false)? {
                return Ok(*message);
            }
        }
    }

    fn wait(&self, takes_answers: bool) -> Result<Work, ProtocolError> {
        let mut queue = self.0.lock();
        loop {
            if let Some(message) = queue.message.take() {
                self.0.taken.notify_one();
                return message.map(|message| Work::Message(Box::new(message)));
            }
            if takes_answers && std::mem::take(&mut queue.answered) {
                return Ok(Work::Answer);
            }
            queue = self
                .0
                .arrived
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn has_message(&self) -> bool {
        self.0.lock().message.is_some()
    }
}

impl Drop for Inbox {
    fn drop(&mut self) {
        self.0.lock().closed = true;
        self.0.taken.notify_one();
    }
}

impl ChildConnection {
    pub(in crate::renderer_process::child) fn answer_signal(&self) -> AnswerSignal {
        self.inbox.signal()
    }

    /// Delivers an answer and runs the tasks that are due because of it.
    pub(super) fn run_answered_tasks(&mut self) -> Result<(), String> {
        let Some(document) = self.document.as_ref().map(DocumentRuntime::id) else {
            return Ok(());
        };
        let started = Instant::now();
        loop {
            // The browser's clock advance, if one is on its way, stays separate.
            self.advance_document_with_clock(document, 0, 1, false)?;
            self.stages.finish();
            let continues = self
                .document
                .as_ref()
                .is_some_and(|runtime| runtime.id() == document && runtime.has_due_script_task());
            if !continues || self.inbox.has_message() || started.elapsed() >= ANSWER_SLICE {
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests;
