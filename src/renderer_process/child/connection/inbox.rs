//! What the page's thread does next: a browser message, or the answer to work it started.
//!
//! Workers and media operations answer from other threads. The page used to look for answers when
//! the browser's timer came round, which passes through the window's thread; while that thread
//! drew a video, each answer waited about 16 ms. A live player hands over one frame of sound of
//! 21 ms for each answer, so playback kept running dry. An answer now wakes the page itself.
//!
//! What scripts fetch is read ahead while the page works. When it was read one piece at a time, a
//! busy page took about five pieces between its tasks, and one megabyte of live video took ten
//! seconds to reach the player. The page's own resources are not: they would arrive in smaller
//! groups, each with a layout of its own, which doubled the layouts of an MDN page.
use super::*;
use std::collections::HashSet;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

/// How long the tasks that follow an answer may go on before the browser gets a turn.
const ANSWER_SLICE: Duration = Duration::from_millis(4);
/// Fetched data read ahead of a busy page. The browser sends stylesheets and scripts first, but
/// cannot put them before what has been read, so this stays small.
const MAX_READ_AHEAD_BYTES: usize = 1024 * 1024;
/// Charged for each message, so that many small ones count too.
const MESSAGE_OVERHEAD_BYTES: usize = 256;

pub(super) enum Work {
    Message(Box<BrowserMessage>),
    /// A worker or a media operation has answered.
    Answer,
}

#[derive(Default)]
struct Queue {
    /// Each message with its cost, if it is fetched data.
    messages: VecDeque<(Result<BrowserMessage, ProtocolError>, Option<usize>)>,
    /// Unfinished requests of scripts, whose responses are read ahead.
    fetches: HashSet<u64>,
    /// The cost of the queued fetched data.
    read_ahead: usize,
    /// Whether another kind of message is queued. Nothing is read after one.
    holds_task: bool,
    answered: bool,
    closed: bool,
}

impl Queue {
    fn has_room(&self) -> bool {
        !self.holds_task && self.read_ahead < MAX_READ_AHEAD_BYTES
    }

    fn put(&mut self, message: Result<BrowserMessage, ProtocolError>) {
        let cost = self.fetched_cost(&message);
        self.read_ahead += cost.unwrap_or(0);
        self.holds_task |= cost.is_none();
        // Only fetched data can be queued before it. The browser itself sends input before the
        // responses it still holds.
        if matches!(message, Ok(BrowserMessage::Input(_))) {
            self.messages.push_front((message, cost));
        } else {
            self.messages.push_back((message, cost));
        }
    }

    /// What a message counts towards `MAX_READ_AHEAD_BYTES`; `None` when it is not fetched data.
    fn fetched_cost(&mut self, message: &Result<BrowserMessage, ProtocolError>) -> Option<usize> {
        let (fetched, bytes) = match message.as_ref().ok()? {
            BrowserMessage::FetchResponseStart(head) => {
                (self.fetches.contains(&head.request_id), 0)
            }
            BrowserMessage::FetchResponseChunk(chunk) => {
                (self.fetches.contains(&chunk.transfer_id), chunk.bytes.len())
            }
            BrowserMessage::FetchResponseEnd(end) => (self.fetches.remove(&end.request_id), 0),
            BrowserMessage::FetchResponseAbort(abort) => {
                (self.fetches.remove(&abort.request_id), 0)
            }
            _ => return None,
        };
        fetched.then_some(bytes + MESSAGE_OVERHEAD_BYTES)
    }

    fn take(&mut self) -> Option<Result<BrowserMessage, ProtocolError>> {
        let (message, cost) = self.messages.pop_front()?;
        match cost {
            Some(cost) => self.read_ahead -= cost,
            None => self.holds_task = false,
        }
        Some(message)
    }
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

    /// Waits until another message may be read. Returns false when the page is gone.
    ///
    /// Apart from fetched data, only one message is read ahead, which leaves the others in the
    /// pipe. A busy page then slows the browser's writer down, and the browser can still put an
    /// urgent message before them.
    fn wait_for_room(&self) -> bool {
        let mut queue = self.lock();
        while !queue.has_room() && !queue.closed {
            queue = self
                .taken
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
        !queue.closed
    }

    fn put(&self, message: Result<BrowserMessage, ProtocolError>) {
        self.lock().put(message);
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
                while sink.wait_for_room() {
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

    /// Lets the response of a script's request be read ahead.
    pub(super) fn expect_fetch(&self, request_id: u64) {
        self.0.lock().fetches.insert(request_id);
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
            if let Some(message) = queue.take() {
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
        !self.0.lock().messages.is_empty()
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
