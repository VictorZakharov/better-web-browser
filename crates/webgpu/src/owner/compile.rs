//! Background compilation for `create*PipelineAsync`.
//!
//! The owner resolves every referenced object first, so a worker holds only
//! immutable native references. Results return through the owner's queue and
//! never touch its thread-local error scopes.
use super::{Compiled, Work};
use crate::protocol::Id;
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

/// Pages often wait for dozens of pipelines before their first frame. Half of
/// the processors shorten that wait and leave the rest to the page itself.
fn workers() -> usize {
    std::thread::available_parallelism().map_or(2, |count| (count.get() / 2).clamp(2, 8))
}
/// Naga and FXC recurse on nested author expressions.
const STACK_BYTES: usize = 16 * 1024 * 1024;

type Build = Box<dyn FnOnce() -> Compiled + Send>;

struct Job {
    device: Id,
    id: Id,
    request: u64,
    build: Build,
}

pub(super) struct Compiler {
    owner: Sender<Work>,
    jobs: RefCell<Option<Sender<Job>>>,
}

impl Compiler {
    pub(super) fn new(owner: Sender<Work>) -> Self {
        Self {
            owner,
            jobs: RefCell::new(None),
        }
    }

    pub(super) fn submit(&self, device: Id, id: Id, request: u64, build: Build) {
        let mut jobs = self.jobs.borrow_mut();
        let sender = jobs.get_or_insert_with(|| {
            let (sender, receiver) = channel();
            let receiver = Arc::new(Mutex::new(receiver));
            for _ in 0..workers() {
                let (receiver, owner) = (receiver.clone(), self.owner.clone());
                // A missing worker leaves its peers; none at all runs inline.
                let _ = std::thread::Builder::new()
                    .name("breeze-webgpu-compile".into())
                    .stack_size(STACK_BYTES)
                    .spawn(move || work(&receiver, &owner));
            }
            sender
        });
        if let Err(error) = sender.send(Job {
            device,
            id,
            request,
            build,
        }) {
            run(error.0, &self.owner);
        }
    }
}

fn work(receiver: &Mutex<Receiver<Job>>, owner: &Sender<Work>) {
    loop {
        let job = {
            let receiver = receiver.lock().unwrap_or_else(|error| error.into_inner());
            receiver.recv()
        };
        let Ok(job) = job else { return };
        if !run(job, owner) {
            return;
        }
    }
}

fn run(job: Job, owner: &Sender<Work>) -> bool {
    let build = job.build;
    let result = catch_unwind(AssertUnwindSafe(build)).unwrap_or(Compiled::Panicked);
    owner
        .send(Work::Compiled {
            device: job.device,
            id: job.id,
            request: job.request,
            result,
        })
        .is_ok()
}
