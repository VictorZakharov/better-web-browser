//! Threads that stay ready between canvas paints.
//!
//! Loading a game paints thousands of small shapes into its textures. Starting threads for one
//! costs more than the shape, while waking a waiting one takes microseconds.
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Half of the machine at most, and never so many that waking them dominates.
const MAX_THREADS: usize = 12;
/// A page that stopped painting keeps no threads.
const IDLE: Duration = Duration::from_secs(5);

/// How many threads may paint together, with the calling one.
pub(super) fn available_threads() -> usize {
    let available = std::thread::available_parallelism().map_or(1, usize::from);
    (available / 2).clamp(1, MAX_THREADS)
}

struct Work(*const (dyn Fn() + Sync));
// SAFETY: the pointee is `Sync`, and `run` keeps it alive while any thread may use it.
unsafe impl Send for Work {}
unsafe impl Sync for Work {}

#[derive(Default)]
struct Tickets {
    /// Helpers that may still join.
    open: usize,
    running: usize,
}

struct Job {
    work: Work,
    tickets: Mutex<Tickets>,
    left: Condvar,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Arc<Job>>,
    threads: usize,
    waiting: usize,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue {
    jobs: VecDeque::new(),
    threads: 0,
    waiting: 0,
});
static WAKE: Condvar = Condvar::new();

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Closes a job even when the caller's own share of the work panics.
struct Close<'a>(&'a Arc<Job>);

impl Drop for Close<'_> {
    fn drop(&mut self) {
        lock(&QUEUE).jobs.retain(|job| !Arc::ptr_eq(job, self.0));
        let mut tickets = lock(&self.0.tickets);
        tickets.open = 0;
        while tickets.running != 0 {
            tickets = self
                .0
                .left
                .wait(tickets)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Calls `work` here and on up to `threads - 1` others. It must share out the work itself, so
/// that the caller finishes it when no other thread is free. A helper that panics is ignored.
pub(super) fn run(threads: usize, work: &(dyn Fn() + Sync)) {
    let helpers = threads.min(available_threads()).saturating_sub(1);
    if helpers == 0 {
        return work();
    }
    // SAFETY: only the lifetime changes. `Close` returns after every helper that took a ticket
    // has left `work`, and no ticket is given out afterwards.
    let erased = unsafe {
        std::mem::transmute::<*const (dyn Fn() + Sync + '_), *const (dyn Fn() + Sync + 'static)>(
            work,
        )
    };
    let job = Arc::new(Job {
        work: Work(erased),
        tickets: Mutex::new(Tickets {
            open: helpers,
            running: 0,
        }),
        left: Condvar::new(),
    });
    let mut queue = lock(&QUEUE);
    queue.jobs.push_back(job.clone());
    let missing = helpers.saturating_sub(queue.waiting);
    let started = missing.min((available_threads() - 1).saturating_sub(queue.threads));
    queue.threads += started;
    drop(queue);
    let close = Close(&job);
    for _ in 0..helpers - started {
        WAKE.notify_one();
    }
    for _ in 0..started {
        let thread = std::thread::Builder::new().name("breeze-canvas-paint".into());
        if thread.spawn(serve).is_err() {
            lock(&QUEUE).threads -= 1;
        }
    }
    work();
    drop(close);
}

fn serve() {
    let mut queue = lock(&QUEUE);
    loop {
        if let Some(job) = join_next(&mut queue) {
            drop(queue);
            // SAFETY: this thread holds a ticket, so `run` has not returned.
            let work = unsafe { &*job.work.0 };
            let _ = catch_unwind(AssertUnwindSafe(work));
            lock(&job.tickets).running -= 1;
            job.left.notify_all();
            queue = lock(&QUEUE);
            continue;
        }
        queue.waiting += 1;
        let (next, waited) = WAKE
            .wait_timeout(queue, IDLE)
            .unwrap_or_else(PoisonError::into_inner);
        queue = next;
        queue.waiting -= 1;
        if waited.timed_out() && queue.jobs.is_empty() {
            queue.threads -= 1;
            return;
        }
    }
}

fn join_next(queue: &mut Queue) -> Option<Arc<Job>> {
    while let Some(job) = queue.jobs.front() {
        let mut tickets = lock(&job.tickets);
        if tickets.open != 0 {
            tickets.open -= 1;
            tickets.running += 1;
            drop(tickets);
            return Some(job.clone());
        }
        drop(tickets);
        queue.jobs.pop_front();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn every_share_is_done_once_when_callers_compete() {
        std::thread::scope(|scope| {
            for _ in 0..6 {
                scope.spawn(|| {
                    for round in 0..300 {
                        let (next, sum) = (AtomicUsize::new(0), AtomicUsize::new(0));
                        run(1 + round % 9, &|| {
                            loop {
                                let index = next.fetch_add(1, Ordering::Relaxed);
                                if index >= 40 {
                                    return;
                                }
                                sum.fetch_add(index, Ordering::Relaxed);
                            }
                        });
                        assert_eq!(sum.into_inner(), 780);
                    }
                });
            }
        });
        assert!(lock(&QUEUE).threads < MAX_THREADS);
    }

    #[test]
    fn a_failing_share_reaches_only_its_own_caller() {
        let caller = std::thread::current().id();
        let failed = catch_unwind(AssertUnwindSafe(|| {
            run(4, &|| {
                assert_ne!(std::thread::current().id(), caller, "the caller's share");
            });
        }));
        assert!(failed.is_err());
        let count = AtomicUsize::new(0);
        run(4, &|| {
            count.fetch_add(1, Ordering::Relaxed);
            if std::thread::current().id() != caller {
                panic!("a helper's share");
            }
        });
        assert!(count.into_inner() >= 1);
    }
}
