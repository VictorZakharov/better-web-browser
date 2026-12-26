//! Messages from a worker to its creator, its ports, the browser and the console.
use super::*;

pub(super) fn dispatch(
    operation: &str,
    args: &[JsValue],
    state: &mut WorkerHostState,
) -> JsResult<Option<JsValue>> {
    let sent = match operation {
        "workerPost" => post(args, state),
        "workerServiceInfo" => return Ok(Some(js_string(state.service_info.clone()))),
        "workerServiceEmit" => emit_to_browser(args, state),
        "workerPortPost" => post_to_port(args, state),
        "workerPortClosed" => {
            state.port_events.push(WorkerPortEvent::Closed {
                endpoint: argument_id(args, 1),
            });
            Ok(())
        }
        "console" => log_to_console(args, state),
        _ => return Ok(None),
    };
    sent.map(|()| Some(JsValue::undefined()))
}

fn post(args: &[JsValue], state: &mut WorkerHostState) -> JsResult<()> {
    state.messages.push(argument_string(args, 1)?.into());
    Ok(())
}

fn emit_to_browser(args: &[JsValue], state: &mut WorkerHostState) -> JsResult<()> {
    let payload = argument_string(args, 1)?;
    if state.service_info.is_empty()
        || payload.len() > crate::renderer_protocol::MAX_WORKER_SERVICE_PAYLOAD_BYTES
    {
        return Err(JsNativeError::range()
            .with_message("The worker message exceeds the browser limit")
            .into());
    }
    state.service_messages.push(payload);
    Ok(())
}

fn post_to_port(args: &[JsValue], state: &mut WorkerHostState) -> JsResult<()> {
    state.port_events.push(WorkerPortEvent::Message {
        endpoint: argument_id(args, 1),
        serialized: argument_string(args, 2)?,
    });
    Ok(())
}

fn log_to_console(args: &[JsValue], state: &mut WorkerHostState) -> JsResult<()> {
    let level = argument_string(args, 1)?;
    let message = argument_string(args, 2)?;
    state.console.push(format!("{level}: {message}"));
    Ok(())
}
