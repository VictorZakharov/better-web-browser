//! One native owner thread. Realm callers never move ANGLE contexts across threads.
use super::{
    BackendContexts, MAX_COMMAND_BYTES, MAX_CONTEXTS, MAX_UPLOAD_BYTES, PixelReply, gl, json,
};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, Mutex, OnceLock, Weak, mpsc},
    time::Duration,
};

const RESPONSE_TIMEOUT: Duration = Duration::from_secs(3);
/// A batch may hold shader compiles and uploads that each had the time above to themselves.
const BATCH_TIMEOUT: Duration = Duration::from_secs(10);
static OWNER: OnceLock<Option<mpsc::SyncSender<Request>>> = OnceLock::new();
static RETIRED: Mutex<Vec<u32>> = Mutex::new(Vec::new());
type Bitmap = (u32, u32, Vec<u8>);
enum Operation {
    Create(u32, u32, String, Weak<()>, bool),
    Command(u32, String, Option<Vec<u8>>),
    /// A query whose asker may stop waiting for the answer.
    Poll(u32, String),
    Batch(Vec<(u32, super::command_batch::Entry)>),
    Pixels(u32, String, Option<Vec<u8>>),
    Snapshot(u32, bool),
    GpuFrame(u32),
    PaintFallback(u32),
    TaskBoundary(Vec<u32>),
    ResourceDiagnostics(Vec<u32>),
    Profiling(Vec<u32>, bool),
    #[cfg(test)]
    NativeTest(fn()),
}
enum Reply {
    Created(Option<u32>),
    Command(Value),
    Batch(Vec<u32>),
    Pixels(PixelReply),
    Snapshot(Option<Bitmap>),
    GpuFrame(Result<super::GpuFrameExport, String>),
    PaintFallback(Result<Option<Bitmap>, String>),
    TaskBoundary(Vec<u32>, FenceNews),
    ResourceDiagnostics(Vec<String>),
    Profiling,
    #[cfg(test)]
    NativeTest(Option<String>),
}
struct Request {
    operation: Operation,
    reply: mpsc::SyncSender<Reply>,
}

#[cfg(test)]
mod ownership_tests;
mod realm;
pub use realm::Contexts;
pub(super) use realm::FenceNews;
mod submission;
use submission::{Submitted, submit};

fn request(operation: Operation) -> Option<Reply> {
    submit(operation)?.wait()
}

fn owner() -> Option<&'static mpsc::SyncSender<Request>> {
    OWNER
        .get_or_init(|| {
            // Realms bound their own queues, see `MAX_FLIGHTS`. This thread owns display creation,
            // GLSL compiler TLS, drawing and final destruction for every realm in the renderer.
            let (sender, incoming) = mpsc::sync_channel(256);
            std::thread::Builder::new()
                .name("breeze-webgl".into())
                .stack_size(8 * 1024 * 1024)
                .spawn(move || run(incoming))
                .ok()
                .map(|_| sender)
        })
        .as_ref()
}

fn run(incoming: mpsc::Receiver<Request>) {
    let mut backend = BackendContexts::default();
    let mut leases: HashMap<u32, Weak<()>> = HashMap::new();
    loop {
        let pending = incoming.recv_timeout(Duration::from_millis(10));
        let retired = std::mem::take(
            &mut *RETIRED
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        for id in retired {
            backend.remove(id);
            leases.remove(&id);
        }
        leases.retain(|id, lease| {
            if lease.strong_count() == 0 {
                backend.remove(*id);
                false
            } else {
                true
            }
        });
        let Request { operation, reply } = match pending {
            Ok(request) => request,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                backend.progress_compilers();
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let batch_ids: HashSet<_> = match &operation {
            Operation::Batch(commands) => commands
                .iter()
                .flat_map(super::command_batch::contexts)
                .copied()
                .collect(),
            _ => HashSet::new(),
        };
        let (response, orphan) = match operation {
            Operation::Create(width, height, options, lease, profiling) => {
                let id = if lease.strong_count() == 0 {
                    None
                } else {
                    backend.create(width, height, &options)
                };
                if let Some(id) = id {
                    leases.insert(id, lease);
                    backend.set_profiling(&[id], profiling);
                }
                (Reply::Created(id), id)
            }
            Operation::Command(id, command, bytes) => (
                Reply::Command(backend.execute_owned(id, &command, bytes)),
                Some(id),
            ),
            Operation::Poll(id, command) => {
                (Reply::Command(backend.execute(id, &command, None)), None)
            }
            Operation::Batch(commands) => (Reply::Batch(backend.execute_batch(commands)), None),
            Operation::Snapshot(id, straight_alpha) => (
                Reply::Snapshot(if straight_alpha {
                    backend.canvas_snapshot(id)
                } else {
                    backend.snapshot(id)
                }),
                Some(id),
            ),
            Operation::GpuFrame(id) => (Reply::GpuFrame(backend.gpu_frame(id)), Some(id)),
            Operation::PaintFallback(id) => {
                (Reply::PaintFallback(backend.paint_fallback(id)), Some(id))
            }
            Operation::TaskBoundary(ids) => {
                let (lost, news) = backend.complete_task(&ids);
                for id in &lost {
                    leases.remove(id);
                }
                (Reply::TaskBoundary(lost, news), None)
            }
            Operation::ResourceDiagnostics(ids) => (
                Reply::ResourceDiagnostics(backend.resource_diagnostics(&ids)),
                None,
            ),
            Operation::Profiling(ids, enabled) => {
                backend.set_profiling(&ids, enabled);
                (Reply::Profiling, None)
            }
            Operation::Pixels(id, command, bytes) => (
                Reply::Pixels(backend.read_pixels_owned(id, &command, bytes)),
                Some(id),
            ),
            #[cfg(test)]
            Operation::NativeTest(probe) => {
                let error = std::panic::catch_unwind(probe).err().map(|payload| {
                    payload
                        .downcast_ref::<String>()
                        .cloned()
                        .or_else(|| payload.downcast_ref::<&str>().map(|text| (*text).into()))
                        .unwrap_or_else(|| "native test panicked".into())
                });
                (Reply::NativeTest(error), None)
            }
        };
        // A timed-out creation/command cannot leave an unowned native context alive.
        if reply.send(response).is_err() {
            for id in orphan.into_iter().chain(batch_ids) {
                backend.remove(id);
                leases.remove(&id);
            }
        }
    }
}
fn retire(ids: impl Iterator<Item = u32>) {
    // Destruction never waits behind a full upload queue. Every accepted name is
    // retired once; the number of live native contexts bounds this cleanup list.
    RETIRED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .extend(ids);
}

#[cfg(test)]
pub(super) fn run_native_test(probe: fn()) {
    // Direct capability probes must obey the production single-owner contract.
    // Parallel Rust test threads must not drive the shared ANGLE display while
    // other contexts are executing on the owner. Preserve failures on the caller
    // rather than unwinding and permanently killing the shared owner thread.
    match request(Operation::NativeTest(probe)) {
        Some(Reply::NativeTest(None)) => {}
        Some(Reply::NativeTest(Some(error))) => panic!("{error}"),
        _ => panic!("native test owner did not reply"),
    }
}
