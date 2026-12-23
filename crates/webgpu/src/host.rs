//! The realm-side handle of one owner thread.
use crate::events::{Event, Events};
use crate::owner::{Owner, Work};
use crate::presentation::{Frames, Snapshot, SnapshotRequest};
use crate::protocol::Message;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// Posted bytes the owner has not consumed. A page that uploads faster than the
/// driver accepts data waits here instead of growing the renderer.
const MAX_PENDING_BYTES: usize = 64 * 1024 * 1024;
/// Owner threads are native resources; a page can create any number of realms.
const MAX_OWNERS: usize = 24;
/// Operations kept until the owner is woken once for all of them.
const MAX_WAITING: usize = 16;
const MAX_WAITING_BYTES: usize = 256 * 1024;
const MAX_WAITING_TEXT: usize = 16 * 1024;
/// The bindings write the operation first.
const PRESENT: &str = r#"{"op":"presentCanvas""#;
const SUBMIT: &str = r#"{"op":"submit""#;
const STACK_BYTES: usize = 8 * 1024 * 1024;
const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(10);

static OWNERS: AtomicUsize = AtomicUsize::new(0);

pub(crate) struct OwnerPermit;
impl OwnerPermit {
    fn acquire() -> Option<Self> {
        OWNERS
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                (count < MAX_OWNERS).then_some(count + 1)
            })
            .ok()
            .map(|_| Self)
    }
}
impl Drop for OwnerPermit {
    fn drop(&mut self) {
        OWNERS.fetch_sub(1, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(crate) struct Backlog {
    bytes: Mutex<usize>,
    drained: Condvar,
}

impl Backlog {
    fn add(&self, bytes: usize) {
        let guard = self.bytes.lock().unwrap_or_else(|error| error.into_inner());
        // One oversized upload is admitted alone rather than refused.
        let mut pending = self
            .drained
            .wait_while(guard, |pending| {
                *pending != 0 && pending.saturating_add(bytes) > MAX_PENDING_BYTES
            })
            .unwrap_or_else(|error| error.into_inner());
        *pending += bytes;
    }

    pub(crate) fn consume(&self, bytes: usize) {
        let mut pending = self.bytes.lock().unwrap_or_else(|error| error.into_inner());
        *pending = pending.saturating_sub(bytes);
        self.drained.notify_all();
    }

    /// The owner is gone; never leave a sender waiting for it.
    pub(crate) fn close(&self) {
        *self.bytes.lock().unwrap_or_else(|error| error.into_inner()) = 0;
        self.drained.notify_all();
    }
}

struct Link {
    sender: Sender<Work>,
    backlog: Arc<Backlog>,
}

/// One realm's WebGPU state. The owner thread starts with the first adapter
/// request, so pages that never use WebGPU create no device or thread.
#[derive(Default)]
pub struct WebGpu {
    link: Option<Link>,
    events: Events,
    frames: Frames,
    waiting: Vec<(String, Vec<u8>)>,
    waiting_bytes: usize,
    /// Native bytes the garbage collector already knows about.
    reported: i64,
}

impl WebGpu {
    /// How much native storage grew since the last call, for the JavaScript
    /// heap's pressure estimate. Wrappers are tiny, so without this a page that
    /// drops devices or textures would run out of memory before a collection.
    pub fn external_memory_change(&mut self) -> Option<i64> {
        const STEP: u64 = 1024 * 1024;
        if !self.active() && self.reported == 0 {
            return None;
        }
        let bytes = if self.active() {
            i64::try_from(Self::process_storage_bytes()).unwrap_or(i64::MAX)
        } else {
            0
        };
        let change = bytes - self.reported;
        if change.unsigned_abs() < STEP && bytes != 0 {
            return None;
        }
        self.reported = bytes;
        (change != 0).then_some(change)
    }

    /// Queue one operation. `bytes` belongs to operations that document it.
    ///
    /// Most operations wait for a few more: waking the owner for each one cost
    /// the page more than the operation. Every reader of the owner's results
    /// sends what waits, and the bindings poll for events after each operation.
    pub fn post(&mut self, json: String, bytes: Vec<u8>) {
        if self.link.is_none() && !self.start_for(&json) {
            return;
        }
        if json.starts_with(PRESENT)
            && let Ok(Message::PresentCanvas { canvas }) = serde_json::from_str(&json)
        {
            self.frames.queue(canvas);
        }
        let urgent = json.starts_with(PRESENT)
            || json.starts_with(SUBMIT)
            || json.contains("\"request\":")
            || json.len() > MAX_WAITING_TEXT;
        self.waiting_bytes += bytes.len();
        self.waiting.push((json, bytes));
        if urgent || self.waiting.len() >= MAX_WAITING || self.waiting_bytes > MAX_WAITING_BYTES {
            self.flush();
        }
    }

    /// Hands every waiting operation to the owner.
    pub fn flush(&mut self) {
        if self.waiting.is_empty() {
            return;
        }
        let batch = std::mem::take(&mut self.waiting);
        let bytes = std::mem::take(&mut self.waiting_bytes);
        if let Some(link) = &self.link {
            link.backlog.add(bytes);
            if link.sender.send(Work::Batch(batch)).is_err() {
                link.backlog.close();
            }
        }
    }

    /// Starts the owner for a first adapter request; nothing else can come first.
    fn start_for(&mut self, json: &str) -> bool {
        match serde_json::from_str(json) {
            Ok(Message::RequestAdapter { request, .. }) => match self.start() {
                Ok(link) => {
                    self.link = Some(link);
                    return true;
                }
                // Web content observes the same result as missing hardware.
                Err(_) => self.events.resolve(request, serde_json::Value::Null),
            },
            Ok(_) => self
                .events
                .protocol("WebGPU message preceded its adapter request"),
            Err(error) => self
                .events
                .protocol(&format!("rejected WebGPU message: {error}")),
        }
        false
    }

    fn start(&self) -> Result<Link, String> {
        let permit = OwnerPermit::acquire().ok_or("too many WebGPU realms")?;
        let (sender, receiver): (_, Receiver<Work>) = channel();
        let backlog = Arc::new(Backlog::default());
        let (events, frames) = (self.events.clone(), self.frames.clone());
        let (own_sender, own_backlog) = (sender.clone(), backlog.clone());
        std::thread::Builder::new()
            .name("breeze-webgpu".into())
            .stack_size(STACK_BYTES)
            .spawn(move || {
                // Native objects are single-threaded, so they are born here.
                let mut owner = Owner::new(events, frames, own_sender, own_backlog);
                owner.run(receiver);
                drop(owner);
                drop(permit);
            })
            .map_err(|error| error.to_string())?;
        Ok(Link { sender, backlog })
    }

    /// Completed promises, errors and lifecycle events, in owner order.
    pub fn drain(&mut self) -> Vec<Event> {
        self.flush();
        self.events.drain()
    }

    pub fn has_events(&mut self) -> bool {
        self.flush();
        !self.events.is_empty()
    }

    pub fn active(&self) -> bool {
        self.link.is_some()
    }

    /// Copy the newest canvas pixels as straight-alpha RGBA8. This waits for the
    /// GPU, so only explicit reads and software presentation use it.
    pub fn snapshot(&mut self, canvas: u64) -> Option<Snapshot> {
        self.flush();
        let link = self.link.as_ref()?;
        let (reply, result) = channel();
        link.sender
            .send(Work::Snapshot(SnapshotRequest { canvas, reply }))
            .ok()?;
        result.recv_timeout(SNAPSHOT_TIMEOUT).ok().flatten()
    }

    /// The newest completed GPU frame of a canvas, without waiting for the GPU.
    pub fn frame(&self, canvas: u64) -> crate::presentation::Export {
        let export = self.frames.export(canvas);
        // The compositor frees slots without telling the producer. A realm that
        // still polls this canvas is the signal to try the waiting copy again.
        if export.pending
            && let Some(link) = &self.link
        {
            let _ = link.sender.send(Work::RetryFrame(canvas));
        }
        export
    }

    /// Bound the frames queued ahead of the GPU before the next one starts.
    pub fn pace(&self, canvas: u64) {
        self.frames.pace(canvas);
    }

    /// End every device of this realm. Pending promises stay unresolved, as for
    /// any destroyed document or terminated worker.
    pub fn clear(&mut self) {
        self.waiting.clear();
        self.waiting_bytes = 0;
        if let Some(link) = self.link.take() {
            let _ = link.sender.send(Work::Stop);
        }
        self.events = Events::default();
        self.frames = Frames::default();
    }

    /// Total admitted native storage of this renderer process.
    pub fn process_storage_bytes() -> u64 {
        crate::ledger::charged_bytes()
    }
}

impl Drop for WebGpu {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_backlog_blocks_until_the_owner_consumes_it() {
        let backlog = Arc::new(Backlog::default());
        backlog.add(MAX_PENDING_BYTES * 2);
        let waiting = backlog.clone();
        let sender = std::thread::spawn(move || waiting.add(1));
        std::thread::sleep(Duration::from_millis(20));
        assert!(!sender.is_finished());
        backlog.consume(MAX_PENDING_BYTES * 2);
        sender.join().unwrap();
        assert_eq!(*backlog.bytes.lock().unwrap(), 1);
    }

    #[test]
    fn messages_before_an_adapter_request_start_no_thread() {
        let mut gpu = WebGpu::default();
        gpu.post(r#"{"op":"destroy","id":1}"#.into(), Vec::new());
        gpu.post("not json".into(), Vec::new());
        assert!(!gpu.active());
        assert_eq!(gpu.drain().len(), 2);
    }

    #[test]
    fn operations_wait_for_a_reader_a_submission_or_a_full_batch() {
        let mut gpu = WebGpu::default();
        let (sender, receiver) = channel();
        gpu.link = Some(Link {
            sender,
            backlog: Arc::default(),
        });
        let mut sizes = |gpu: &mut WebGpu, act: &dyn Fn(&mut WebGpu)| {
            act(gpu);
            receiver
                .try_iter()
                .map(|work| match work {
                    Work::Batch(batch) => batch.len(),
                    _ => panic!("unexpected work"),
                })
                .collect::<Vec<_>>()
        };
        let post = |gpu: &mut WebGpu, json: &str| gpu.post(json.into(), Vec::new());
        let destroy = r#"{"op":"destroy","id":1}"#;
        assert_eq!(sizes(&mut gpu, &|gpu| post(gpu, destroy)), [0; 0]);
        assert_eq!(sizes(&mut gpu, &|gpu| drop(gpu.drain())), [1]);
        let submit = r#"{"op":"submit","device":1,"buffers":[]}"#;
        assert_eq!(
            sizes(&mut gpu, &|gpu| {
                post(gpu, destroy);
                post(gpu, submit);
            }),
            [2]
        );
        assert_eq!(
            sizes(&mut gpu, &|gpu| (0..MAX_WAITING)
                .for_each(|_| post(gpu, destroy))),
            [MAX_WAITING]
        );
    }
}
