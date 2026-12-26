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
mod owner;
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
                .spawn(move || owner::run(incoming))
                .ok()
                .map(|_| sender)
        })
        .as_ref()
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
