//! Threads that decode pictures while the page keeps drawing. They end when nothing waits.
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, MutexGuard, PoisonError};

const MAX_THREADS: usize = 4;

type Job = Box<dyn FnOnce() + Send>;

struct Queue {
    jobs: VecDeque<Job>,
    threads: usize,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue {
    jobs: VecDeque::new(),
    threads: 0,
});

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn work() {
    loop {
        let mut queue = queue();
        let Some(job) = queue.jobs.pop_front() else {
            queue.threads -= 1;
            return;
        };
        drop(queue);
        // A decoder that panics drops its reply channel, which reads as an undecodable picture.
        let _ = catch_unwind(AssertUnwindSafe(job));
    }
}

/// Runs `job` on a decoding thread. Returns `false`, without running it, if none can start.
pub(crate) fn run(job: impl FnOnce() + Send + 'static) -> bool {
    let mut queue = queue();
    if queue.threads < MAX_THREADS {
        let thread = std::thread::Builder::new().name("breeze-image-decode".into());
        if thread.spawn(work).is_ok() {
            queue.threads += 1;
        } else if queue.threads == 0 {
            return false;
        }
    }
    queue.jobs.push_back(Box::new(job));
    true
}
