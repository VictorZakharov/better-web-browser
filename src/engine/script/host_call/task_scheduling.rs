//! Clocks, timers and queued tasks of a document.
use super::*;

/// The identifier in the first argument. `kind` names it in the error for zero.
fn positive_id(args: &[JsValue], kind: &str) -> JsResult<u32> {
    match argument_id(args, 1) {
        0 => Err(JsNativeError::range()
            .with_message(format!("{kind} identifiers must be positive integers"))
            .into()),
        id => Ok(id),
    }
}

pub(super) fn clock_and_timer_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "performanceNow" => JsValue::from(state.performance_clock.now()),
        "performanceTimeOrigin" => JsValue::from(state.performance_clock.time_origin()),
        "animationFrameSchedule" => {
            let id = positive_id(args, "animation task")?;
            state.schedule_animation_frame(id);
            JsValue::from(id)
        }
        "animationFrameCancel" => {
            state.cancel_animation_frame(argument_id(args, 1));
            JsValue::undefined()
        }
        "timerSchedule" => {
            let id = positive_id(args, "timer")?;
            let delay = argument_duration(args, 2);
            let repeat = args.get(3).and_then(JsValue::as_boolean).unwrap_or(false);
            state.schedule_timer(id, delay, repeat);
            JsValue::from(id)
        }
        "timerCancel" => {
            let cancelled = state.cancel_timer(argument_id(args, 1));
            JsValue::from(cancelled)
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}

/// Requests of the resize and intersection observers.
pub(super) fn observer_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    match operation {
        "resizeObserverSchedule" => state.resize_observers_pending = true,
        "intersectionObserverSchedule" => state.intersection_observers_pending = true,
        "intersectionObserverTask" => state.intersection_task_pending = true,
        "intersectionObserverDelay" => {
            let id = argument_id(args, 1);
            let delay = argument_duration(args, 2);
            let handle = state.timers.queue_task(TaskSource::Rendering, delay, id);
            state.timer_handles.insert(id, handle);
            return Ok(Some(JsValue::from(id)));
        }
        "resizeObserverDefer" => {
            state.resize_observers_pending = true;
            state.resize_observers_deferred = true;
        }
        "resizeObserverFrame" => state.resize_observers_deferred = false,
        _ => return Ok(None),
    }
    Ok(Some(JsValue::undefined()))
}

/// Tasks that script queues from one task source.
pub(super) fn task_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let id = match operation {
        "performanceTaskSchedule" => {
            queue_task(args, state, TaskSource::PerformanceTimeline, Duration::ZERO)
        }
        "fontTaskSchedule" => queue_task(args, state, TaskSource::FontLoading, Duration::ZERO),
        "webGpuTaskSchedule" => {
            queue_task(args, state, TaskSource::WebGpu, argument_duration(args, 2))
        }
        "mediaTaskSchedule" => queue_task(
            args,
            state,
            TaskSource::MediaElement,
            argument_duration(args, 2),
        ),
        "audioTaskSchedule" => queue_task(
            args,
            state,
            TaskSource::WebAudio,
            argument_duration(args, 2),
        ),
        "bufferTaskSchedule" => queue_task(args, state, TaskSource::SourceBuffer, Duration::ZERO),
        "domTaskSchedule" => queue_task(args, state, TaskSource::DomManipulation, Duration::ZERO),
        _ => return Ok(None),
    };
    id.map(|id| Some(JsValue::from(id)))
}

fn queue_task(
    args: &[JsValue],
    state: &mut HostState,
    source: TaskSource,
    delay: Duration,
) -> JsResult<u32> {
    let id = positive_id(args, "task")?;
    let handle = state.timers.queue_task(source, delay, id);
    state.timer_handles.insert(id, handle);
    Ok(id)
}

pub(super) fn idle_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "idleSchedule" => {
            let id = positive_id(args, "idle callback")?;
            // Timeouts start at registration, not at the beginning of a long-running task.
            let now = state.timers.now().saturating_add(
                state
                    .task_started
                    .map(|started| started.elapsed())
                    .unwrap_or_default(),
            );
            state
                .idle_callbacks
                .schedule(id, now, argument_duration(args, 2));
            JsValue::from(id)
        }
        "idleCancel" => {
            state.idle_callbacks.cancel(argument_id(args, 1));
            JsValue::undefined()
        }
        "idleTimeRemaining" => {
            let next_task = state.timers.next_due_time();
            JsValue::from(state.idle_callbacks.remaining(
                argument_id(args, 1),
                state.timers.now(),
                next_task,
                state.idle_deadline_blocked(),
            ))
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}
