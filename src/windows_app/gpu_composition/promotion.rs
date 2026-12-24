//! When a page without GPU canvases is still worth composing on the GPU.
//!
//! A changed canvas invalidates the whole page, because its pixels blend with everything painted
//! over and under it. The CPU painter then repeats every full-page gradient, mask and shadow for
//! each animation frame. A page that keeps changing canvases is composed from the same retained
//! bitmaps on the GPU instead, and keeps that path until its document changes or it declines.
use std::time::{Duration, Instant};

/// Consecutive canvas updates, each within `ANIMATION_GAP` of the one before, that identify an
/// animation. A page that draws its canvas once or twice never creates a device.
const ANIMATED_UPDATES: u32 = 4;
const ANIMATION_GAP: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(in crate::windows_app) struct PagePromotion {
    updates: u32,
    last: Option<Instant>,
    promoted: bool,
    declined: bool,
}

impl PagePromotion {
    pub(in crate::windows_app) fn record_canvas_update(&mut self, now: Instant) {
        let continues = self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) <= ANIMATION_GAP);
        self.updates = if continues { self.updates + 1 } else { 1 };
        self.last = Some(now);
        self.promoted |= self.updates >= ANIMATED_UPDATES;
    }

    /// An effect that the browser process samples needs a frame for every display refresh.
    pub(super) fn record_motion(&mut self) {
        self.promoted = true;
    }

    /// Returns the page to the CPU painter until its document changes.
    pub(super) fn decline(&mut self) {
        self.declined = true;
    }

    pub(super) fn is_promoted(&self) -> bool {
        self.promoted && !self.declined
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn promoted_after(updates: u32, gap: Duration) -> PagePromotion {
        let start = Instant::now();
        let mut promotion = PagePromotion::default();
        for index in 0..updates {
            promotion.record_canvas_update(start + gap * index);
        }
        promotion
    }

    #[test]
    fn only_a_sustained_animation_promotes_its_page() {
        let frame = Duration::from_millis(16);
        assert!(!promoted_after(ANIMATED_UPDATES - 1, frame).is_promoted());
        assert!(promoted_after(ANIMATED_UPDATES, frame).is_promoted());
        assert!(!promoted_after(40, Duration::from_secs(1)).is_promoted());
    }

    #[test]
    fn a_declined_page_stays_on_the_cpu_painter() {
        let mut promotion = promoted_after(ANIMATED_UPDATES, Duration::from_millis(16));
        promotion.decline();
        promotion.record_canvas_update(Instant::now());
        assert!(!promotion.is_promoted());
    }
}
