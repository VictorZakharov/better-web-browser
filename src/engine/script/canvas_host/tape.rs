//! Canvas paints that run after the call that asked for them.
//!
//! A page that builds its textures while it loads calls thousands of paints and looks at the
//! pixels once, at the end. Here the paints of one agent wait in the order of the calls. A helper
//! thread runs them while the script goes on, and reading a canvas runs or waits for whatever it
//! still needs. The order never changes, so the pixels are those of painting at once.
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Less than this is painted sooner by the script's thread when it reads the canvas. The helper
/// takes it only once nothing else has for a while.
const EAGER_PIXELS: usize = 64 * 1024;
/// Waiting paints own copies of their arguments, and bitmaps that the page may have dropped.
const MAX_JOBS: usize = 1024;
const MAX_PIXELS: usize = 256 * 1024 * 1024;
const IDLE: Duration = Duration::from_secs(5);

type Paint = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct State {
    jobs: VecDeque<(usize, Paint)>,
    pixels: usize,
    posted: u64,
    done: u64,
    running: bool,
    helper: bool,
    closed: bool,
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

    /// Runs the first waiting paint. The caller has checked that no other one is running.
    fn run<'a>(&'a self, mut state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        let Some((pixels, paint)) = state.jobs.pop_front() else {
            return state;
        };
        state.running = true;
        drop(state);
        // A paint that fails leaves its own shape out and nothing else.
        let _ = catch_unwind(AssertUnwindSafe(paint));
        let mut state = self.lock();
        state.running = false;
        state.pixels -= pixels;
        state.done += 1;
        self.finished.notify_all();
        state
    }

    fn settle(&self, target: u64) {
        let mut state = self.lock();
        while state.done < target.min(state.posted) {
            state = if state.running {
                let waited = self.finished.wait(state);
                waited.unwrap_or_else(PoisonError::into_inner)
            } else {
                self.run(state)
            };
        }
    }

    fn help(&self) {
        let mut state = self.lock();
        let mut overdue = false;
        while !state.closed {
            if !state.running && !state.jobs.is_empty() && (overdue || state.pixels >= EAGER_PIXELS)
            {
                state = self.run(state);
                continue;
            }
            if overdue && state.jobs.is_empty() {
                break;
            }
            let (next, waited) = self
                .work
                .wait_timeout(state, IDLE)
                .unwrap_or_else(PoisonError::into_inner);
            state = next;
            overdue = waited.timed_out();
        }
        state.helper = false;
    }
}

impl Tape {
    /// Queues a paint of about `pixels` and returns the number to settle for it.
    pub fn post(&self, pixels: usize, paint: impl FnOnce() + Send + 'static) -> u64 {
        let mut state = self.0.lock();
        if state.jobs.len() >= MAX_JOBS || state.pixels >= MAX_PIXELS {
            let half = state.posted - state.jobs.len() as u64 / 2;
            drop(state);
            self.settle(half);
            state = self.0.lock();
        }
        state.jobs.push_back((pixels, Box::new(paint)));
        state.pixels += pixels;
        state.posted += 1;
        let number = state.posted;
        let start = !std::mem::replace(&mut state.helper, true);
        let eager = state.pixels >= EAGER_PIXELS;
        drop(state);
        if start {
            let shared = self.0.clone();
            let thread = std::thread::Builder::new().name("breeze-canvas-tape".into());
            if thread.spawn(move || shared.help()).is_err() {
                // Reading the canvas still paints everything.
                self.0.lock().helper = false;
            }
        } else if eager {
            self.0.work.notify_one();
        }
        number
    }

    /// Returns once the paint with this number, and all before it, are in their bitmaps.
    pub fn settle(&self, number: u64) {
        self.0.settle(number);
    }
}

impl Drop for Tape {
    /// The bitmaps belong to an isolate that is about to go.
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.closed = true;
        let dropped = std::mem::take(&mut state.jobs);
        while state.running {
            state = self
                .0
                .finished
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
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
    fn paints_keep_their_order_whichever_thread_runs_them() {
        for pixels in [1, EAGER_PIXELS, MAX_PIXELS / 3] {
            let tape = Tape::default();
            let (seen, paint) = numbers();
            for index in 0..3 * MAX_JOBS {
                let number = tape.post(pixels, paint(index));
                assert_eq!(number, index as u64 + 1);
                if index % 97 == 0 {
                    tape.settle(number);
                    assert_eq!(seen.lock().unwrap().len(), index + 1);
                }
            }
            tape.settle(u64::MAX);
            assert!(seen.lock().unwrap().iter().copied().eq(0..3 * MAX_JOBS));
        }
    }

    #[test]
    fn a_failing_paint_does_not_stop_the_others() {
        let tape = Tape::default();
        let (seen, paint) = numbers();
        tape.post(1, || panic!("a paint that fails"));
        tape.settle(tape.post(1, paint(7)));
        assert_eq!(*seen.lock().unwrap(), [7]);
    }

    #[test]
    fn large_paints_run_without_being_asked_for() {
        let tape = Tape::default();
        let (send, receive) = std::sync::mpsc::channel();
        tape.post(EAGER_PIXELS, move || send.send(()).unwrap());
        receive.recv_timeout(Duration::from_secs(20)).unwrap();
    }

    #[test]
    fn closing_waits_for_the_running_paint_and_drops_the_rest() {
        let tape = Tape::default();
        let (seen, paint) = numbers();
        let (started, running) = std::sync::mpsc::channel();
        let first = paint(1);
        tape.post(EAGER_PIXELS, move || {
            started.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(30));
            first();
        });
        running.recv_timeout(Duration::from_secs(20)).unwrap();
        tape.post(EAGER_PIXELS, paint(2));
        drop(tape);
        assert_eq!(*seen.lock().unwrap(), [1]);
    }
}
