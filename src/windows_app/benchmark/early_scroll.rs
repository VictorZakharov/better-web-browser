//! Page-ready scrolling trace for diagnosing UI-thread responsiveness.

mod summary;

use super::super::*;
use std::fmt::Write;
use summary::TraceSummary;

const TRACE_INTERVAL: Duration = Duration::from_millis(16);
const COMPLETION_GRACE: Duration = Duration::from_millis(250);
/// How long to wait for a page that has nothing to scroll in its first presentation.
const CONTENT_WAIT: Duration = Duration::from_secs(10);
/// Trace ticks count from one, so zero can announce that `CONTENT_WAIT` is over.
const CONTENT_WAIT_OVER: usize = 0;

#[derive(Clone, Copy, Default)]
pub(in crate::windows_app) struct BenchmarkActivity {
    pub(in crate::windows_app) style_time: Duration,
    pub(in crate::windows_app) layout_time: Duration,
    pub(in crate::windows_app) paint_time: Duration,
    pub(in crate::windows_app) script_time: Duration,
    pub(in crate::windows_app) layout_rebuilds: usize,
    pub(in crate::windows_app) display_items_invalidated: usize,
    pub(in crate::windows_app) paint_count: usize,
    pub(in crate::windows_app) script_tasks: usize,
    pub(in crate::windows_app) invalidated_nodes: usize,
    pub(in crate::windows_app) full_style_rebuilds: usize,
}

impl BenchmarkActivity {
    /// Adds work that the page's own process reported. Its script, style and layout never run
    /// on the browser's thread, but a report can still arrive between two scroll frames.
    pub(in crate::windows_app) fn record_renderer_work(
        &mut self,
        scripts: usize,
        layout_passes: usize,
        [script, style, layout]: [Duration; 3],
    ) {
        self.script_tasks += scripts;
        self.layout_rebuilds += layout_passes;
        self.script_time += script;
        self.style_time += style;
        self.layout_time += layout;
    }

    fn since(self, previous: Self) -> ActivityDelta {
        ActivityDelta {
            style_time: self.style_time.saturating_sub(previous.style_time),
            layout_time: self.layout_time.saturating_sub(previous.layout_time),
            paint_time: self.paint_time.saturating_sub(previous.paint_time),
            script_time: self.script_time.saturating_sub(previous.script_time),
            layout_rebuilds: self
                .layout_rebuilds
                .saturating_sub(previous.layout_rebuilds),
            display_items_invalidated: self
                .display_items_invalidated
                .saturating_sub(previous.display_items_invalidated),
            paint_count: self.paint_count.saturating_sub(previous.paint_count),
            script_tasks: self.script_tasks.saturating_sub(previous.script_tasks),
            invalidated_nodes: self
                .invalidated_nodes
                .saturating_sub(previous.invalidated_nodes),
            full_style_rebuilds: self
                .full_style_rebuilds
                .saturating_sub(previous.full_style_rebuilds),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct ActivityDelta {
    style_time: Duration,
    layout_time: Duration,
    paint_time: Duration,
    script_time: Duration,
    layout_rebuilds: usize,
    display_items_invalidated: usize,
    paint_count: usize,
    script_tasks: usize,
    invalidated_nodes: usize,
    full_style_rebuilds: usize,
}

struct EarlyScrollSample {
    scheduled: Duration,
    handled: Duration,
    input_to_paint: Duration,
    frame_work: Duration,
    scroll_y: i32,
    activity: ActivityDelta,
}

pub(in crate::windows_app) struct EarlyScrollTrace {
    duration: Duration,
    started: Option<Instant>,
    awaits_content: bool,
    initial_scroll_y: Option<i32>,
    previous_activity: BenchmarkActivity,
    samples: Vec<EarlyScrollSample>,
    direction: i32,
}

impl EarlyScrollTrace {
    pub(super) fn six_seconds() -> Self {
        Self {
            duration: Duration::from_secs(6),
            started: None,
            awaits_content: false,
            initial_scroll_y: None,
            previous_activity: BenchmarkActivity::default(),
            samples: Vec::new(),
            direction: 1,
        }
    }

    pub(super) fn schedule(
        &mut self,
        window: Hwnd,
        settle: Duration,
        activity: BenchmarkActivity,
        initial_scroll_y: i32,
    ) {
        let started = self.begin(activity, initial_scroll_y);
        let duration = self.duration;
        let window = window as usize;
        std::thread::spawn(move || {
            let sample_count = (duration.as_millis() / TRACE_INTERVAL.as_millis()).max(1) as usize;
            for sequence in 1..=sample_count {
                let deadline = started + TRACE_INTERVAL * sequence as u32;
                if let Some(delay) = deadline.checked_duration_since(Instant::now()) {
                    std::thread::sleep(delay);
                }
                if unsafe { PostMessageW(window as Hwnd, WM_APP_EARLY_SCROLL_TICK, sequence, 0) }
                    == 0
                {
                    return;
                }
            }
            // Leave a short tail after sampling so work deferred during continuous scrolling can
            // resume and remain represented in the benchmark report.
            let finish_at = started + settle.max(duration + COMPLETION_GRACE);
            if let Some(delay) = finish_at.checked_duration_since(Instant::now()) {
                std::thread::sleep(delay);
            }
            unsafe {
                PostMessageW(window as Hwnd, WM_APP_BENCHMARK_FINISH, 0, 0);
            }
        });
    }

    pub(super) fn initial_scroll_y(&self) -> Option<i32> {
        self.initial_scroll_y
    }

    fn begin(&mut self, activity: BenchmarkActivity, initial_scroll_y: i32) -> Instant {
        let started = Instant::now();
        self.started = Some(started);
        self.awaits_content = false;
        self.initial_scroll_y = Some(initial_scroll_y);
        self.previous_activity = activity;
        started
    }

    fn target_scroll(&mut self, current: i32, maximum: i32, step: i32) -> i32 {
        if maximum <= 0 {
            return 0;
        }
        let next = current.saturating_add(step.saturating_mul(self.direction));
        if next >= maximum {
            self.direction = -1;
            maximum
        } else if next <= 0 {
            self.direction = 1;
            0
        } else {
            next
        }
    }

    fn record(
        &mut self,
        sequence: usize,
        handled_at: Instant,
        painted_at: Instant,
        scroll_y: i32,
        activity: BenchmarkActivity,
    ) {
        let Some(started) = self.started else {
            return;
        };
        let scheduled = TRACE_INTERVAL * sequence as u32;
        let handled = handled_at.saturating_duration_since(started);
        let expected = started + scheduled;
        let sample = EarlyScrollSample {
            scheduled,
            handled,
            input_to_paint: painted_at.saturating_duration_since(expected),
            frame_work: painted_at.saturating_duration_since(handled_at),
            scroll_y,
            activity: activity.since(self.previous_activity),
        };
        self.previous_activity = activity;
        self.samples.push(sample);
    }

    pub(super) fn to_json(&self) -> String {
        let summary = TraceSummary::from_samples(&self.samples);
        let mut json = String::new();
        let _ = write!(
            json,
            concat!(
                "{{\n",
                "    \"duration_ms\": {:.3},\n",
                "    \"interval_ms\": {:.3},\n",
                "    \"summary\": {},\n",
                "    \"samples\": ["
            ),
            milliseconds(self.duration),
            milliseconds(TRACE_INTERVAL),
            summary.to_json(),
        );
        for (index, sample) in self.samples.iter().enumerate() {
            if index > 0 {
                json.push(',');
            }
            let activity = sample.activity;
            let _ = write!(
                json,
                concat!(
                    "\n      {{\"scheduled_ms\": {:.3}, \"handled_ms\": {:.3}, ",
                    "\"input_to_paint_ms\": {:.3}, \"frame_work_ms\": {:.3}, ",
                    "\"scroll_y\": {}, \"style_ms\": {:.3}, \"layout_ms\": {:.3}, ",
                    "\"display_items_invalidated\": {}, \"paint_ms\": {:.3}, ",
                    "\"paint_count\": {}, \"script_ms\": {:.3}, ",
                    "\"script_tasks\": {}, \"invalidated_nodes\": {}, ",
                    "\"layout_rebuilds\": {}, \"full_style_rebuilds\": {}}}"
                ),
                milliseconds(sample.scheduled),
                milliseconds(sample.handled),
                milliseconds(sample.input_to_paint),
                milliseconds(sample.frame_work),
                sample.scroll_y,
                milliseconds(activity.style_time),
                milliseconds(activity.layout_time),
                activity.display_items_invalidated,
                milliseconds(activity.paint_time),
                activity.paint_count,
                milliseconds(activity.script_time),
                activity.script_tasks,
                activity.invalidated_nodes,
                activity.layout_rebuilds,
                activity.full_style_rebuilds,
            );
        }
        json.push_str("\n    ]\n  }");
        json
    }
}

fn milliseconds(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000.0
}

impl BrowserState {
    /// The first presentation can precede the content that makes a page scrollable. Starting
    /// then would record frames that had nothing to paint, so the trace waits for a later one.
    pub(super) unsafe fn defer_early_scroll_until_scrollable(&mut self) -> bool {
        let scrollable = self.content_height > self.viewport_height();
        let window = self.window;
        let Some(benchmark) = self.benchmark.as_mut() else {
            return false;
        };
        if scrollable || benchmark.error.is_some() {
            return false;
        }
        let Some(trace) = benchmark.early_scroll.as_mut() else {
            return false;
        };
        if !std::mem::replace(&mut trace.awaits_content, true) {
            let window = window as usize;
            std::thread::spawn(move || {
                std::thread::sleep(CONTENT_WAIT);
                unsafe {
                    PostMessageW(
                        window as Hwnd,
                        WM_APP_EARLY_SCROLL_TICK,
                        CONTENT_WAIT_OVER,
                        0,
                    );
                }
            });
        }
        true
    }

    pub(in crate::windows_app) fn early_scroll_awaits_content(&self) -> bool {
        self.benchmark
            .as_ref()
            .and_then(|benchmark| benchmark.early_scroll.as_ref())
            .is_some_and(|trace| trace.awaits_content)
    }

    fn give_up_waiting_for_scrollable_content(&mut self) {
        if !self.early_scroll_awaits_content() {
            return;
        }
        if let Some(benchmark) = self.benchmark.as_mut() {
            benchmark.error.get_or_insert_with(|| {
                format!(
                    "early-scroll trace: the page had nothing to scroll after {} s",
                    CONTENT_WAIT.as_secs()
                )
            });
        }
        self.finish_benchmark_after_completion();
    }

    pub(in crate::windows_app) unsafe fn handle_early_scroll_tick(&mut self, sequence: usize) {
        if sequence == CONTENT_WAIT_OVER {
            self.give_up_waiting_for_scrollable_content();
            return;
        }
        let maximum = (self.content_height - self.viewport_height()).max(0);
        let step = self.scale(42);
        let current = self.scroll_y;
        let target = self
            .benchmark
            .as_mut()
            .and_then(|benchmark| benchmark.early_scroll.as_mut())
            .map(|trace| trace.target_scroll(current, maximum, step));
        let Some(target) = target else {
            return;
        };
        let handled_at = Instant::now();
        self.scroll_to(target);
        // scroll_to owns frame completion: UpdateWindow for interactive windows and a retained
        // display-list offscreen substitute when this window is deliberately hidden.
        let painted_at = Instant::now();
        let activity = self
            .benchmark
            .as_ref()
            .map(|benchmark| benchmark.activity)
            .unwrap_or_default();
        let scroll_y = self.scroll_y;
        if let Some(trace) = self
            .benchmark
            .as_mut()
            .and_then(|benchmark| benchmark.early_scroll.as_mut())
        {
            trace.record(sequence, handled_at, painted_at, scroll_y, activity);
        }
    }

    pub(in crate::windows_app) fn record_benchmark_paint(&mut self, duration: Duration) {
        if let Some(benchmark) = self.benchmark.as_mut() {
            benchmark.activity.paint_time += duration;
            benchmark.activity.paint_count += 1;
        }
    }

    pub(in crate::windows_app) fn record_benchmark_layout(
        &mut self,
        duration: Duration,
        damage: DisplayListDamage,
    ) {
        self.record_performance_activity(PerformanceActivity::Layout, duration);
        if let Some(benchmark) = self.benchmark.as_mut() {
            benchmark.activity.layout_time += duration;
            benchmark.activity.layout_rebuilds += 1;
            benchmark.activity.display_items_invalidated += damage.changed_items;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_preserves_the_scroll_position_from_before_sampling() {
        let mut trace = EarlyScrollTrace::six_seconds();
        assert_eq!(trace.initial_scroll_y(), None);

        trace.begin(BenchmarkActivity::default(), 240);

        assert_eq!(trace.initial_scroll_y(), Some(240));
    }
}
