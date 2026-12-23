//! Canvas paints that run after the call that asked for them.
//!
//! A page that builds its textures while it loads calls thousands of paints and looks at the
//! pixels once, at the end. Here the paints wait in the order of the calls. Helper threads run
//! them while the script goes on, and reading a canvas runs or waits for whatever it still needs.
//! A paint changes one bitmap and owns the rest of its input, so the paints of a bitmap keep
//! their order and different bitmaps do not wait for each other.
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Less than this is painted sooner by the script's thread when it reads the canvas. A helper
/// takes it only once nothing else has for a while.
const EAGER_PIXELS: usize = 64 * 1024;
/// Waiting paints own copies of their arguments, and bitmaps that the page may have dropped.
const MAX_JOBS: usize = 1024;
const MAX_PIXELS: usize = 256 * 1024 * 1024;
/// Large shapes are shared out by the painters themselves; this is for many small canvases.
const MAX_HELPERS: usize = 4;
const IDLE: Duration = Duration::from_secs(5);

type Paint = Box<dyn FnOnce() + Send>;

struct Job {
    bitmap: usize,
    pixels: usize,
    paint: Paint,
}

#[derive(Default)]
struct State {
    jobs: VecDeque<Job>,
    pixels: usize,
    /// The bitmaps being painted, each by one thread.
    running: Vec<usize>,
    helpers: usize,
    waiting: usize,
    closed: bool,
}

impl State {
    /// The first paint that no earlier one holds back.
    fn ready(&self) -> Option<usize> {
        let free = |job: &Job| !self.running.contains(&job.bitmap);
        self.jobs.iter().position(free)
    }
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    work: Condvar,
    finished: Condvar,
}

#[derive(Default)]
pub(in crate::engine::script) struct Tape(Arc<Shared>);

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs the paint at `index`, which must be the first of its bitmap, with none running.
    fn run<'a>(&'a self, mut state: MutexGuard<'a, State>, index: usize) -> MutexGuard<'a, State> {
        let Some(job) = state.jobs.remove(index) else {
            return state;
        };
        state.running.push(job.bitmap);
        drop(state);
        // A paint that fails leaves its own shape out and nothing else.
        let _ = catch_unwind(AssertUnwindSafe(job.paint));
        let mut state = self.lock();
        state.running.retain(|bitmap| *bitmap != job.bitmap);
        state.pixels -= job.pixels;
        self.finished.notify_all();
        state
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        let waited = self.finished.wait(state);
        waited.unwrap_or_else(PoisonError::into_inner)
    }

    fn settle(&self, bitmap: usize) {
        let mut state = self.lock();
        loop {
            state = if state.running.contains(&bitmap) {
                self.wait(state)
            } else if let Some(index) = state.jobs.iter().position(|job| job.bitmap == bitmap) {
                self.run(state, index)
            } else {
                return;
            };
        }
    }

    /// Paints until no more than half of what may wait is left.
    fn make_room<'a>(&'a self, mut state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        while state.jobs.len() > MAX_JOBS / 2 || state.pixels > MAX_PIXELS / 2 {
            state = match state.ready() {
                Some(index) => self.run(state, index),
                None if state.running.is_empty() => return state,
                None => self.wait(state),
            };
        }
        state
    }

    fn help(&self) {
        let mut state = self.lock();
        let mut overdue = false;
        while !state.closed {
            let eager = overdue || state.pixels >= EAGER_PIXELS;
            if let Some(index) = state.ready().filter(|_| eager) {
                state = self.run(state, index);
                continue;
            }
            if overdue && state.jobs.is_empty() {
                break;
            }
            state.waiting += 1;
            let (next, waited) = self
                .work
                .wait_timeout(state, IDLE)
                .unwrap_or_else(PoisonError::into_inner);
            state = next;
            state.waiting -= 1;
            overdue = waited.timed_out();
        }
        state.helpers -= 1;
    }
}

impl Tape {
    /// Queues a paint of about `pixels` in `bitmap`, a number of its own for every live bitmap.
    pub fn post(&self, bitmap: usize, pixels: usize, paint: impl FnOnce() + Send + 'static) {
        let mut state = self.0.lock();
        if state.jobs.len() >= MAX_JOBS || state.pixels >= MAX_PIXELS {
            state = self.0.make_room(state);
        }
        state.jobs.push_back(Job {
            bitmap,
            pixels,
            paint: Box::new(paint),
        });
        state.pixels += pixels;
        let eager = state.pixels >= EAGER_PIXELS && state.ready().is_some();
        let start =
            state.waiting == 0 && (state.helpers == 0 || eager && state.helpers < MAX_HELPERS);
        state.helpers += usize::from(start);
        drop(state);
        if start {
            let shared = self.0.clone();
            let thread = std::thread::Builder::new().name("breeze-canvas-tape".into());
            if thread.spawn(move || shared.help()).is_err() {
                // Reading the canvas still paints everything.
                self.0.lock().helpers -= 1;
            }
        } else if eager {
            self.0.work.notify_one();
        }
    }

    /// Returns once every paint queued for this bitmap is in it.
    pub fn settle(&self, bitmap: usize) {
        self.0.settle(bitmap);
    }
}

impl Drop for Tape {
    /// The bitmaps belong to an isolate that is about to go.
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.closed = true;
        let dropped = std::mem::take(&mut state.jobs);
        while !state.running.is_empty() {
            state = self.0.wait(state);
        }
        drop(state);
        drop(dropped);
        self.0.work.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers() -> (Arc<Mutex<Vec<usize>>>, impl Fn(usize) -> Paint) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let paint = move |index| -> Paint {
            let log = log.clone();
            Box::new(move || log.lock().unwrap().push(index))
        };
        (seen, paint)
    }

    #[test]
    fn a_bitmaps_paints_keep_their_order_whichever_thread_runs_them() {
        for pixels in [1, EAGER_PIXELS, MAX_PIXELS / 3] {
            let tape = Tape::default();
            let logs = [numbers(), numbers(), numbers()];
            for index in 0..3 * MAX_JOBS {
                let bitmap = index % logs.len();
                let (seen, paint) = &logs[bitmap];
                tape.post(bitmap, pixels, paint(index));
                if index % 97 == 0 {
                    tape.settle(bitmap);
                    assert_eq!(seen.lock().unwrap().len(), index / logs.len() + 1);
                }
            }
            for (bitmap, (seen, _)) in logs.iter().enumerate() {
                tape.settle(bitmap);
                let expected = (bitmap..3 * MAX_JOBS).step_by(logs.len());
                assert!(seen.lock().unwrap().iter().copied().eq(expected));
            }
        }
    }

    #[test]
    fn reading_a_bitmap_does_not_wait_for_another() {
        let tape = Tape::default();
        let (seen, paint) = numbers();
        let (finish, wait) = std::sync::mpsc::channel::<()>();
        let (started, running) = std::sync::mpsc::channel();
        tape.post(1, EAGER_PIXELS, move || {
            started.send(()).unwrap();
            wait.recv().unwrap();
        });
        running.recv_timeout(Duration::from_secs(20)).unwrap();
        tape.post(2, 1, paint(2));
        tape.settle(2);
        assert_eq!(*seen.lock().unwrap(), [2]);
        finish.send(()).unwrap();
        tape.settle(1);
    }

    #[test]
    fn a_failing_paint_does_not_stop_the_others() {
        let tape = Tape::default();
        let (seen, paint) = numbers();
        tape.post(1, 1, || panic!("a paint that fails"));
        tape.post(1, 1, paint(7));
        tape.settle(1);
        assert_eq!(*seen.lock().unwrap(), [7]);
    }

    #[test]
    fn large_paints_run_without_being_asked_for() {
        let tape = Tape::default();
        let (send, receive) = std::sync::mpsc::channel();
        tape.post(1, EAGER_PIXELS, move || send.send(()).unwrap());
        receive.recv_timeout(Duration::from_secs(20)).unwrap();
    }

    #[test]
    fn closing_waits_for_the_running_paint_and_drops_the_rest() {
        let tape = Tape::default();
        let (seen, paint) = numbers();
        let (started, running) = std::sync::mpsc::channel();
        let first = paint(1);
        tape.post(1, EAGER_PIXELS, move || {
            started.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(30));
            first();
        });
        running.recv_timeout(Duration::from_secs(20)).unwrap();
        tape.post(1, EAGER_PIXELS, paint(2));
        drop(tape);
        assert_eq!(*seen.lock().unwrap(), [1]);
    }
}
