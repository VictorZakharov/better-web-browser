//! Clocks, timers and queued tasks of a worker.
use super::*;

pub(super) fn dispatch(
    operation: &str,
    args: &[JsValue],
    state: &mut WorkerHostState,
) -> JsResult<Option<JsValue>> {
    let source = match operation {
        "performanceTaskSchedule" => TaskSource::PerformanceTimeline,
        "mediaCapabilitiesTaskSchedule" => TaskSource::MediaElement,
        "fontTaskSchedule" => TaskSource::FontLoading,
        "webGpuTaskSchedule" => TaskSource::WebGpu,
        _ => return Ok(timing_call(operation, args, state)),
    };
    queue_task(args, state, source).map(Some)
}

fn queue_task(
    args: &[JsValue],
    state: &mut WorkerHostState,
    source: TaskSource,
) -> JsResult<JsValue> {
    let id = argument_id(args, 1);
    if id == 0 {
        return Err(JsNativeError::range()
            .with_message("task identifiers must be positive integers")
            .into());
    }
    let delay = if source == TaskSource::WebGpu {
        super::binding_helpers::argument_duration(args, 2)
    } else {
        Duration::ZERO
    };
    let handle = state.timers.queue_task(source, delay, id);
    state.timer_handles.insert(id, handle);
    Ok(JsValue::from(id))
}

fn timing_call(operation: &str, args: &[JsValue], state: &mut WorkerHostState) -> Option<JsValue> {
    match operation {
        "performanceNow" => Some(JsValue::from(state.performance_clock.now())),
        "performanceTimeOrigin" => Some(JsValue::from(state.performance_clock.time_origin())),
        "timerSchedule" => {
            let id = argument_id(args, 1);
            let delay = super::binding_helpers::argument_duration(args, 2);
            let repeat = args.get(3).and_then(JsValue::as_boolean).unwrap_or(false);
            state.schedule_timer(id, delay, repeat);
            Some(JsValue::from(id))
        }
        "timerCancel" => {
            let cancelled = state
                .timer_handles
                .remove(&argument_id(args, 1))
                .is_some_and(|handle| state.timers.cancel(handle));
            Some(JsValue::from(cancelled))
        }
        _ => None,
    }
}
