//! Composes a page with running effects once per display refresh, on its own schedule rather
//! than the renderer's.
use super::*;
use better_web_browser::engine::motion::clock;
use better_web_browser::engine::rendering::RefreshRate;

/// How soon a frame that the GPU could not take yet is tried again.
const RETRY: Duration = Duration::from_millis(1);
/// How often a minimized window looks whether it is shown again.
const HIDDEN_CHECK: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(in crate::windows_app) struct MotionSchedule {
    /// The refresh grid every frame of one uninterrupted run is placed on.
    origin: Option<Instant>,
    due: Option<Instant>,
    /// When the frame after the last one belongs on the screen.
    next: Option<Instant>,
    gaps: FrameGaps,
}

/// Time between composed frames while an effect runs: what a viewer sees as smoothness.
#[derive(Default)]
struct FrameGaps {
    last: Option<Instant>,
    frames: u64,
    over_25_ms: u64,
    over_50_ms: u64,
    over_100_ms: u64,
    longest: Duration,
    total: Duration,
}

impl FrameGaps {
    fn record(&mut self, now: Instant, running: bool) {
        if let Some(last) = self.last.replace(now) {
            let gap = now.saturating_duration_since(last);
            self.frames += 1;
            self.total += gap;
            self.longest = self.longest.max(gap);
            for (limit, count) in [
                (25, &mut self.over_25_ms),
                (50, &mut self.over_50_ms),
                (100, &mut self.over_100_ms),
            ] {
                *count += u64::from(gap > Duration::from_millis(limit));
            }
        }
        if !running {
            self.last = None;
        }
    }
}

impl MotionSchedule {
    fn delivered(&mut self, now: Instant, running: bool, rate: RefreshRate) {
        self.gaps.record(now, running);
        if !running {
            self.origin = None;
            self.due = None;
            self.next = None;
            return;
        }
        let origin = *self.origin.get_or_insert(now);
        self.next = Some(origin + rate.next_after(now.saturating_duration_since(origin)));
        self.due = self.next;
    }

    /// Also ends a run that a new document or a return to the CPU painter interrupted.
    pub(super) fn stop(&mut self) {
        self.origin = None;
        self.due = None;
        self.next = None;
        self.gaps.last = None;
    }

    pub(super) fn report(&self) -> serde_json::Value {
        let gaps = &self.gaps;
        serde_json::json!({
            "frames": gaps.frames,
            "average_gap_ms": gaps.total.as_secs_f64() * 1000.0 / gaps.frames.max(1) as f64,
            "longest_gap_ms": gaps.longest.as_secs_f64() * 1000.0,
            "gaps_over_25_ms": gaps.over_25_ms,
            "gaps_over_50_ms": gaps.over_50_ms,
            "gaps_over_100_ms": gaps.over_100_ms,
        })
    }
}

impl BrowserState {
    /// Follows a change to the presented display list.
    pub(in crate::windows_app) unsafe fn page_motion_changed(&mut self) {
        let tab = self.tabs.active_mut();
        tab.page_motion.rebuild(&tab.page_layout.items);
        if tab
            .page_motion
            .is_worth_composing(&tab.page_layout.items, clock::micros())
        {
            self.gpu_page.record_motion();
            self.request_gpu_composition();
        }
    }

    /// Brings the display list to this moment before it is painted.
    pub(super) fn sample_page_motion(&mut self) {
        let tab = self.tabs.active_mut();
        tab.page_motion
            .apply(&mut tab.page_layout.items, clock::micros());
    }

    pub(super) fn page_motion_running(&self) -> bool {
        let tab = self.tabs.active();
        tab.page_motion
            .is_running(&tab.page_layout.items, clock::micros())
    }

    /// Whether the effects need a frame now, whatever else the page waits for.
    pub(super) fn page_motion_frame_due(&self) -> bool {
        self.page_motion_running()
            && self
                .motion_schedule
                .next
                .is_none_or(|next| next <= Instant::now())
    }

    pub(super) fn page_motion_delivered(&mut self) {
        let running = self.page_motion_running();
        self.motion_schedule
            .delivered(Instant::now(), running, self.display_timing.rate);
    }

    pub(super) fn page_motion_waits(&mut self) {
        if self.page_motion_running() {
            self.motion_schedule.due = Some(Instant::now() + RETRY);
        }
    }

    pub(in crate::windows_app) fn page_motion_deadline(&self) -> Option<Instant> {
        self.motion_schedule.due
    }

    pub(in crate::windows_app) unsafe fn service_due_page_motion(&mut self) {
        let now = Instant::now();
        if self.motion_schedule.due.is_none_or(|due| due > now) {
            return;
        }
        self.motion_schedule.due = None;
        if self.processing_background_tab || !self.gpu_page.is_promoted() {
            self.motion_schedule.stop();
            return;
        }
        if IsIconic(self.window) != 0 {
            self.motion_schedule.stop();
            self.motion_schedule.due = Some(now + HIDDEN_CHECK);
            return;
        }
        self.request_gpu_composition();
        self.flush_gpu_composition();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_stay_on_the_refresh_grid_after_a_late_one() {
        let rate = RefreshRate::new(100, 1).unwrap();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut schedule = MotionSchedule::default();
        schedule.delivered(start, true, rate);
        assert_eq!(schedule.due, Some(at(10)));
        schedule.delivered(at(37), true, rate);
        assert_eq!(schedule.due, Some(at(40)));
        assert_eq!((schedule.gaps.frames, schedule.gaps.over_25_ms), (1, 1));
        schedule.delivered(at(40), false, rate);
        assert_eq!(schedule.due, None);
    }

    #[test]
    fn the_pause_between_two_runs_is_not_a_dropped_frame() {
        let mut gaps = FrameGaps::default();
        let start = Instant::now();
        gaps.record(start, true);
        gaps.record(start + Duration::from_millis(10), false);
        gaps.record(start + Duration::from_secs(5), true);
        assert_eq!((gaps.frames, gaps.over_25_ms), (1, 0));
    }
}
