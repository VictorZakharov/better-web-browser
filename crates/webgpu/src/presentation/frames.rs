//! Finished GPU frames, shared between the owner and its realm thread.
use crate::protocol::Id;
use breeze_platform::gpu_frame::GpuFrame;
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// Frames a page may queue ahead of the GPU. Higher values only add latency
/// and memory once the GPU is the bottleneck.
const MAX_QUEUED: usize = 2;
/// A stalled driver must not stop the page's event loop for longer than this.
const PACE_TIMEOUT: Duration = Duration::from_millis(250);

/// What the compositor may show for one canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Export {
    /// The newest completed frame; it stays valid while a later one renders.
    pub frame: Option<GpuFrame>,
    /// A newer frame exists but has not reached a surface yet.
    pub pending: bool,
    /// False when this canvas can only be presented through CPU snapshots.
    pub supported: bool,
}

#[derive(Default)]
struct State {
    export: Export,
    queued: usize,
}

#[derive(Default)]
struct Shared {
    canvases: Mutex<HashMap<Id, State>>,
    advanced: Condvar,
}

#[derive(Clone, Default)]
pub(crate) struct Frames(Arc<Shared>);

impl Frames {
    fn lock(&self) -> MutexGuard<'_, HashMap<Id, State>> {
        self.0
            .canvases
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    pub(crate) fn export(&self, canvas: Id) -> Export {
        self.lock()
            .get(&canvas)
            .map(|state| state.export)
            .unwrap_or_default()
    }

    /// The realm posted a presentation that the owner has not finished.
    pub(crate) fn queue(&self, canvas: Id) {
        let mut canvases = self.lock();
        let state = canvases.entry(canvas).or_default();
        state.queued += 1;
        state.export.pending = true;
        // Assume GPU presentation until the owner reports otherwise, so the
        // first frame does not trigger a needless synchronous readback.
        if state.export.frame.is_none() && state.queued == 1 {
            state.export.supported = true;
        }
    }

    pub(crate) fn pace(&self, canvas: Id) {
        let canvases = self.lock();
        let _ = self
            .0
            .advanced
            .wait_timeout_while(canvases, PACE_TIMEOUT, |canvases| {
                canvases
                    .get(&canvas)
                    .is_some_and(|state| state.queued > MAX_QUEUED)
            });
    }

    /// One queued presentation reached the GPU's completion fence or failed.
    pub(crate) fn finished(&self, canvas: Id) {
        if let Some(state) = self.lock().get_mut(&canvas) {
            state.queued = state.queued.saturating_sub(1);
        }
        self.0.advanced.notify_all();
    }

    pub(crate) fn publish(&self, canvas: Id, export: Export) {
        let mut canvases = self.lock();
        let state = canvases.entry(canvas).or_default();
        state.export = export;
        state.export.pending |= state.queued != 0 && export.supported;
    }

    pub(crate) fn remove(&self, canvas: Id) {
        self.lock().remove(&canvas);
        self.0.advanced.notify_all();
    }

    pub(crate) fn clear(&self) {
        self.lock().clear();
        self.0.advanced.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn pacing_waits_for_a_finished_frame_and_never_forever() {
        let frames = Frames::default();
        for _ in 0..=MAX_QUEUED {
            frames.queue(1);
        }
        let owner = frames.clone();
        let finisher = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(10));
            owner.finished(1);
        });
        let start = Instant::now();
        frames.pace(1);
        assert!(start.elapsed() < PACE_TIMEOUT);
        finisher.join().unwrap();
        frames.queue(1);
        let start = Instant::now();
        frames.pace(1);
        assert!(start.elapsed() >= PACE_TIMEOUT - Duration::from_millis(20));
        frames.remove(1);
        frames.pace(1);
    }

    #[test]
    fn a_queued_presentation_keeps_the_export_pending() {
        let frames = Frames::default();
        frames.queue(1);
        assert!(frames.export(1).pending && frames.export(1).supported);
        frames.publish(
            1,
            Export {
                supported: true,
                ..Export::default()
            },
        );
        assert!(frames.export(1).pending);
        frames.finished(1);
        frames.publish(
            1,
            Export {
                supported: true,
                ..Export::default()
            },
        );
        assert!(!frames.export(1).pending);
        assert_eq!(frames.export(2), Export::default());
    }
}
