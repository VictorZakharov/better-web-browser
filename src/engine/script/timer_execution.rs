//! Bounded timer-task execution for a retained JavaScript realm.

use super::dynamic_scripts::drain_dynamic_scripts;
use super::idle_callbacks::Callback;
use super::*;
use crate::limits::MAX_POST_LOAD_TIMER_CALLBACKS as MAX_TIMER_CALLBACKS_PER_SLICE;

// Each callback and its microtask checkpoint are one indivisible HTML task. Yield between tasks
// after this wall-clock slice so rendering and the renderer control plane get an opportunity to
// run even when many timers became due while another command was in flight.
const TIMER_TASK_WALL_SLICE: Duration = Duration::from_millis(25);

// The embedder normally grants one callback per turn. One small `appendBuffer` takes four
// tasks, and a live player waits for them before it appends its next frame of sound, so
// ready media tasks that follow each other share a turn. Source buffer tasks are short and may
// fill the slice: with eight a turn, only two frames of sound (42 ms) got in, and a page whose
// turns took longer than that could not keep up with a live stream.
const MEDIA_TASKS_PER_TURN: usize = 8;
const BUFFER_TASKS_PER_TURN: usize = crate::engine::scheduler::MAX_BUFFER_TASKS_AHEAD;
const MEDIA_TASK_WALL_SLICE: Duration = Duration::from_millis(4);

#[derive(Debug, Clone, Copy)]
pub(super) struct TimerSlice {
    pub(super) advance: Duration,
    pub(super) max_callbacks: usize,
}

pub(super) fn append_timer_summary(host: &Rc<RefCell<HostState>>, outcome: &mut ScriptOutcome) {
    let timer_summary = host.borrow().timer_summary();
    if !timer_summary.is_empty() {
        outcome
            .diagnostics
            .push(format!("JavaScript timers after settling: {timer_summary}"));
    }
}

pub(super) fn settle_startup_timer_slice(
    context: &mut Context,
    host: &Rc<RefCell<HostState>>,
    outcome: &mut ScriptOutcome,
    dynamic_script_loader: &mut Option<&mut DynamicScriptLoader<'_>>,
    total_bytes: &std::cell::Cell<usize>,
) {
    settle_timer_slice(
        context,
        host,
        outcome,
        dynamic_script_loader,
        total_bytes,
        TimerSlice {
            advance: types::STARTUP_TIMER_SLICE,
            max_callbacks: MAX_TIMER_CALLBACKS_PER_SLICE,
        },
        None,
    );
}

pub(super) fn settle_timer_slice(
    context: &mut Context,
    host: &Rc<RefCell<HostState>>,
    outcome: &mut ScriptOutcome,
    dynamic_script_loader: &mut Option<&mut DynamicScriptLoader<'_>>,
    total_bytes: &std::cell::Cell<usize>,
    slice: TimerSlice,
    mut stage_reporter: Option<&mut dyn FnMut(&str)>,
) {
    let horizon = host.borrow().timers.now().saturating_add(slice.advance);
    let slice_started = Instant::now();

    let mut ran = 0;
    while ran < slice.max_callbacks || continues_media_run(host, ran, slice_started) {
        ran += 1;
        let Some(callback) = take_due_callback(&mut host.borrow_mut(), horizon) else {
            break;
        };
        let is_rendering = matches!(&callback, Callback::Rendering(_));
        let in_idle_period = matches!(&callback, Callback::Idle(task) if !task.timed_out);
        let timer_id = callback.id();
        if in_idle_period {
            host.borrow_mut().begin_idle_task();
        } else {
            host.borrow_mut().begin_task();
        }
        run_callback(context, host, outcome, callback, &mut stage_reporter);
        super::module_lifecycle::drain(context, host, outcome);
        drain_dynamic_scripts(context, host, outcome, dynamic_script_loader, total_bytes);
        if let Err(error) = context.complete_task() {
            outcome.errors.push(format!(
                "JavaScript timer {timer_id} GPU task boundary: {error}"
            ));
        }
        // A mutation is not itself a rendering opportunity. The bounded slice may run several
        // ready tasks; CSSOM View reads synchronously flush pending invalidation when needed.
        // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model
        // Return to the embedder after each background callback and its microtask checkpoint.
        // Accepted input/network completions and rendering can then preempt the remaining batch.
        // Expired idle callbacks execute outside an idle period as queued tasks. They can share
        // the ordinary bounded task slice, without inventing a render after each mutation.
        // https://w3c.github.io/requestidlecallback/#the-idledeadline-interface
        // Publish this rendering opportunity before later timer tasks, including
        // timers queued inside rAF. Its callbacks and promise jobs have completed.
        if is_rendering || in_idle_period || slice_started.elapsed() >= TIMER_TASK_WALL_SLICE {
            break;
        }
    }

    host.borrow_mut().timers.advance_to(horizon);
}

/// Whether the next task may share a turn that has used up its callbacks: it is a ready media
/// element or Web Audio task, and the turn has been short so far.
fn continues_media_run(host: &RefCell<HostState>, ran: usize, started: Instant) -> bool {
    if ran == 0 || started.elapsed() >= MEDIA_TASK_WALL_SLICE {
        return false;
    }
    match host.borrow_mut().timers.ready_source() {
        Some(TaskSource::SourceBuffer) => ran < BUFFER_TASKS_PER_TURN,
        Some(TaskSource::MediaElement | TaskSource::WebAudio) => ran < MEDIA_TASKS_PER_TURN,
        _ => false,
    }
}

fn take_due_callback(host: &mut HostState, horizon: Duration) -> Option<Callback> {
    let due = host.next_callback_due().filter(|due| *due <= horizon)?;
    host.timers.advance_to(due);
    host.take_ready_callback()
}

fn callback_label(context: &mut Context, callback: &Callback) -> String {
    let hook = if callback.is_idle() {
        "__idleLabel"
    } else {
        "__timerLabel"
    };
    context
        .call_global(hook, &[callback.id().into()])
        .and_then(|value| value.to_string(context))
        .map(|value| value.to_std_string_escaped())
        .unwrap_or_else(|_| "unknown callback".to_string())
}

/// Runs one callback and its microtask checkpoint, and records how long they took.
fn run_callback(
    context: &mut Context,
    host: &RefCell<HostState>,
    outcome: &mut ScriptOutcome,
    callback: Callback,
    stage_reporter: &mut Option<&mut dyn FnMut(&str)>,
) {
    let timer_id = callback.id();
    let label = callback_label(context, &callback);
    if let Some(reporter) = stage_reporter.as_deref_mut() {
        reporter(&format!("executing JavaScript timer {timer_id}: {label}"));
    }
    // Keep profiling from earlier script work separate from this callback. Diagnostic
    // selectors opt into host timing; ordinary browsing leaves the profile disabled.
    host.borrow_mut()
        .append_host_call_diagnostics(&mut outcome.diagnostics);
    let callback_started = Instant::now();
    let result = match callback {
        Callback::Timer(id) | Callback::Rendering(id) => {
            context.call_global("__runTimer", &[id.into()])
        }
        Callback::Idle(task) => context.call_global(
            "__runIdleCallback",
            &[task.id.into(), task.period.into(), task.timed_out.into()],
        ),
    };
    let elapsed = callback_started.elapsed();
    if let Err(error) = &result {
        let callback = if label.is_empty() {
            String::new()
        } else {
            format!(" ({label})")
        };
        outcome
            .errors
            .push(format!("JavaScript timer {timer_id}{callback}: {error}"));
    }
    report_slow_callback(
        host,
        outcome,
        format_args!("JavaScript timer {timer_id} ({label})"),
        result.is_err() || elapsed >= Duration::from_millis(16),
    );
    outcome.record_timing("JavaScript timer callback", elapsed);
    // HTML performs a microtask checkpoint after every task. V8 owns the Promise job queue,
    // so drain it here rather than once after a whole batch of timer callbacks.
    if let Some(reporter) = stage_reporter.as_deref_mut() {
        reporter(&format!(
            "draining promise jobs after JavaScript timer {timer_id}: {label}"
        ));
    }
    let jobs_started = Instant::now();
    if let Err(error) = context.run_jobs() {
        outcome
            .errors
            .push(format!("JavaScript timer {timer_id} promise job: {error}"));
    }
    outcome.record_timing("JavaScript timer promise jobs", jobs_started.elapsed());
}

/// Opt-in host diagnostics must expose callbacks that already miss a 60 Hz
/// frame, not just 100 ms stalls. The host keeps each report bounded.
fn report_slow_callback(
    host: &RefCell<HostState>,
    outcome: &mut ScriptOutcome,
    callback: std::fmt::Arguments<'_>,
    is_slow: bool,
) {
    let mut diagnostics = Vec::new();
    host.borrow_mut()
        .append_host_call_diagnostics(&mut diagnostics);
    if is_slow {
        outcome.diagnostics.extend(
            diagnostics
                .into_iter()
                .map(|diagnostic| format!("{callback}: {diagnostic}")),
        );
    }
}
