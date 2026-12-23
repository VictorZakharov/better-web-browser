//! Tells the browser which step a long task is in.
//!
//! The browser names the step when the renderer hangs or a task is slow. A frame passes several
//! steps, and a pipe write for each cost more than some of the steps, so a thread sends only the
//! ones that last.
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// A step this long is worth naming. The browser's own limits are hundreds of times longer.
const REPORT_AFTER: Duration = Duration::from_millis(50);
/// Without a new step for this long the thread sleeps until there is one.
const IDLE_AFTER: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Slot {
    stage: Option<(Instant, String)>,
    asleep: bool,
    closed: bool,
}

type Shared = Arc<(Mutex<Slot>, Condvar)>;

pub(super) struct StageReports {
    shared: Shared,
    send: Option<Box<dyn FnMut(String) + Send>>,
}

impl StageReports {
    /// `send` delivers a step to the browser. It runs on another thread, and never after `finish`
    /// has returned for the step.
    pub(super) fn new(send: impl FnMut(String) + Send + 'static) -> Self {
        Self {
            shared: Shared::default(),
            send: Some(Box::new(send)),
        }
    }

    pub(super) fn begin(&mut self, stage: String) -> Result<(), String> {
        if let Some(send) = self.send.take() {
            let shared = Arc::clone(&self.shared);
            std::thread::Builder::new()
                .name("breeze-task-stage".into())
                .spawn(move || watch(&shared, send))
                .map_err(|error| format!("start the task stage thread: {error}"))?;
        }
        let mut slot = lock(&self.shared);
        slot.stage = Some((Instant::now(), stage));
        if std::mem::take(&mut slot.asleep) {
            self.shared.1.notify_one();
        }
        Ok(())
    }

    /// Ends the current step, so that no later message can be followed by it.
    pub(super) fn finish(&self) {
        lock(&self.shared).stage = None;
    }
}

impl Drop for StageReports {
    fn drop(&mut self) {
        lock(&self.shared).closed = true;
        self.shared.1.notify_one();
    }
}

fn lock(shared: &Shared) -> MutexGuard<'_, Slot> {
    shared.0.lock().unwrap_or_else(PoisonError::into_inner)
}

fn watch(shared: &Shared, mut send: impl FnMut(String)) {
    let mut last_used = Instant::now();
    let mut slot = lock(shared);
    while !slot.closed {
        if let Some((started, _)) = &slot.stage {
            last_used = *started;
            if started.elapsed() >= REPORT_AFTER
                && let Some((_, stage)) = slot.stage.take()
            {
                // Sent under the lock: `finish` waits, so the step cannot follow its task's result.
                send(stage);
            }
        }
        if last_used.elapsed() >= IDLE_AFTER {
            slot.asleep = true;
            slot = shared
                .1
                .wait_while(slot, |slot| slot.asleep && !slot.closed)
                .unwrap_or_else(PoisonError::into_inner);
            last_used = Instant::now();
        } else {
            slot = shared
                .1
                .wait_timeout(slot, REPORT_AFTER / 2)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn only_steps_that_last_are_reported() {
        let (sender, received) = mpsc::channel();
        let mut reports = StageReports::new(move |stage| sender.send(stage).unwrap());
        for index in 0..100 {
            reports.begin(format!("short {index}")).unwrap();
        }
        reports.finish();
        assert!(received.recv_timeout(REPORT_AFTER * 3).is_err());

        reports.begin("long".into()).unwrap();
        assert_eq!(
            received.recv_timeout(Duration::from_secs(20)).unwrap(),
            "long"
        );
        assert!(
            received.recv_timeout(REPORT_AFTER * 3).is_err(),
            "reported once"
        );
        drop(reports);
        assert!(matches!(
            received.recv_timeout(Duration::from_secs(20)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
    }

    #[test]
    fn a_step_after_a_long_pause_wakes_the_thread() {
        let (sender, received) = mpsc::channel();
        let mut reports = StageReports::new(move |stage| sender.send(stage).unwrap());
        reports.begin("first".into()).unwrap();
        received.recv_timeout(Duration::from_secs(20)).unwrap();
        while !lock(&reports.shared).asleep {
            std::thread::sleep(Duration::from_millis(50));
        }
        reports.begin("second".into()).unwrap();
        assert_eq!(
            received.recv_timeout(Duration::from_secs(20)).unwrap(),
            "second"
        );
    }
}
