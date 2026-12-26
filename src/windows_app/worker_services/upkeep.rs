//! Periodic work while workers run: stopping idle ones, giving up on stuck ones, and looking for
//! new versions after a page was opened.

use super::WorkerServices;
use super::jobs::Job;
use super::state::{EventKind, State, WorkerKind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const INTERVAL: Duration = Duration::from_millis(500);
/// How long a service worker without events keeps running, as in other browsers.
const IDLE_LIMIT: Duration = Duration::from_secs(30);
const START_LIMIT: Duration = Duration::from_secs(60);
const EVENT_LIMIT: Duration = Duration::from_secs(300);
/// An opaque response that no page received by then is dropped, with its connection.
const OPAQUE_LIMIT: Duration = Duration::from_secs(60);

static RUNNING: AtomicBool = AtomicBool::new(false);

impl WorkerServices {
    /// Makes sure that the upkeep thread runs. It ends when there is nothing left to watch.
    pub(super) fn keep_up(&self, _state: &mut State) {
        if RUNNING.swap(true, Ordering::AcqRel) {
            return;
        }
        let services = self.clone();
        let spawned = std::thread::Builder::new()
            .name("breeze-worker-upkeep".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(INTERVAL);
                    // Decided under the state's lock, where new work asks for this thread.
                    let done = services.with(|state| {
                        let done = services.tend(state);
                        if done {
                            RUNNING.store(false, Ordering::Release);
                        }
                        done
                    });
                    if done {
                        return;
                    }
                }
            });
        if spawned.is_err() {
            RUNNING.store(false, Ordering::Release);
        }
    }

    fn tend(&self, state: &mut State) -> bool {
        let now = Instant::now();
        for (worker, reason) in overdue_workers(state, now) {
            state.end_run(worker, reason);
        }
        stop_unused_hosts(state);
        state
            .opaque_responses
            .retain(|_, (since, _)| now - *since < OPAQUE_LIMIT);
        self.queue_due_updates(state, now);
        state.hosts.is_empty() && state.updates.is_empty() && state.opaque_responses.is_empty()
    }

    fn queue_due_updates(&self, state: &mut State, now: Instant) {
        let (due, later) = std::mem::take(&mut state.updates)
            .into_iter()
            .partition(|(when, _)| *when <= now);
        state.updates = later;
        for (_, registration) in due {
            if let Some(record) = state.registrations.get_mut(&registration) {
                record.checked = now;
                self.queue(record.origin.clone(), Job::Update { registration }, None);
            }
        }
    }
}

/// The running workers that have to stop, and why.
fn overdue_workers(state: &State, now: Instant) -> Vec<(u32, &'static str)> {
    let mut ended = Vec::new();
    for worker in state.workers.values() {
        let Some(run) = &worker.run else { continue };
        let mut events = state
            .events
            .values()
            .filter(|event| event.worker == worker.id)
            .peekable();
        let busy = events.peek().is_some() || matches!(worker.kind, WorkerKind::Shared { .. });
        let stuck = events.any(|event| is_limited(&event.kind) && now - event.began > EVENT_LIMIT);
        if stuck || !run.started && now - run.began > START_LIMIT {
            ended.push((worker.id, "the worker took too long"));
        } else if run.started && !busy && now - run.used > IDLE_LIMIT {
            ended.push((worker.id, "the worker was idle"));
        }
    }
    ended
}

fn is_limited(kind: &EventKind) -> bool {
    match kind {
        // An installation has its own limit, after which its worker is discarded.
        EventKind::Install(_) => false,
        // Half done means that it only passes on a response, which can be endless.
        EventKind::Fetch { remaining, .. } => *remaining > 1,
        EventKind::Activate | EventKind::Message => true,
    }
}

fn stop_unused_hosts(state: &mut State) {
    let used: Vec<_> = state
        .workers
        .values()
        .filter_map(|worker| worker.run.as_ref())
        .map(|run| run.host.tab)
        .collect();
    state.hosts.retain(|_, host| {
        let keep = used.contains(&host.tab);
        if !keep {
            host.stop();
        }
        keep
    });
}
