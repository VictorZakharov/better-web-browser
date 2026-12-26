//! What the renderer processes add to a report, and the figures derived from a run.

use super::*;
use better_web_browser::renderer_process::RendererSnapshot;

/// Totals and JSON for the renderer processes of one report.
pub(super) struct RendererEvidence {
    /// How many renderers are alive. The totals below cover only these.
    pub(super) running: usize,
    pub(super) working_set: usize,
    pub(super) private_memory: usize,
    pub(super) peak_working_set: usize,
    pub(super) cpu_ticks: u64,
    pub(super) launch_errors: String,
    pub(super) diagnostics: String,
    pub(super) memory_observations: String,
    pub(super) exits: String,
    pub(super) first_failure: Option<String>,
}

impl RendererEvidence {
    pub(super) fn collect(registry: &renderer_lifecycle::RendererTaskRegistry) -> Self {
        let running: Vec<_> = registry
            .renderers
            .iter()
            .filter(|renderer| {
                matches!(
                    renderer.phase,
                    renderer_lifecycle::RendererLifecyclePhase::Running
                        | renderer_lifecycle::RendererLifecyclePhase::Unresponsive
                )
            })
            .filter_map(|renderer| renderer.snapshot.as_ref())
            .collect();
        let total = |amount: fn(&RendererSnapshot) -> usize| {
            running.iter().fold(0_usize, |total, snapshot| {
                total.saturating_add(amount(snapshot))
            })
        };
        // Include retained exited sessions too: zero current live-process totals
        // after a crash must not discard their last known memory evidence.
        let memory_snapshots: Vec<_> = registry
            .renderers
            .iter()
            .filter_map(|renderer| renderer.snapshot.as_ref())
            .collect();
        let exits: Vec<_> = registry
            .renderers
            .iter()
            .filter_map(|renderer| renderer.last_exit.as_ref())
            .collect();
        Self {
            running: running.len(),
            working_set: total(|snapshot| snapshot.working_set),
            private_memory: total(|snapshot| snapshot.private_memory),
            peak_working_set: total(|snapshot| snapshot.peak_working_set),
            cpu_ticks: running.iter().fold(0_u64, |total, snapshot| {
                total.saturating_add(snapshot.cpu_ticks)
            }),
            launch_errors: json_array(
                registry
                    .renderers
                    .iter()
                    .filter_map(|renderer| renderer.launch_error.as_deref()),
            ),
            diagnostics: renderer_diagnostics::to_json(&running),
            memory_observations: renderer_diagnostics::memory_to_json(&memory_snapshots),
            exits: renderer_diagnostics::exits_to_json(&exits),
            first_failure: renderer_diagnostics::first_failure(&exits),
        }
    }
}

pub(super) fn json_array<'a>(texts: impl Iterator<Item = &'a str>) -> String {
    format!(
        "[{}]",
        texts.map(json_string).collect::<Vec<_>>().join(", ")
    )
}

pub(super) fn milliseconds(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000.0
}

pub(super) fn average_cpu_percent(cpu_seconds: f64, elapsed: Duration) -> f64 {
    let processors = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1) as f64;
    if elapsed.is_zero() {
        0.0
    } else {
        cpu_seconds / elapsed.as_secs_f64() / processors * 100.0
    }
}

pub(super) fn navigation_time(benchmark: &BenchmarkRun) -> Duration {
    benchmark
        .navigation_started
        .map(|started| {
            benchmark
                .page_ready
                .saturating_sub(started.duration_since(benchmark.process_started))
        })
        .unwrap_or_default()
}
