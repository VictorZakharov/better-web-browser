//! Script-to-browser bridge of Web Bluetooth and WebUSB. The renderer never touches a device.

use super::super::binding_helpers::{argument_string, js_string};
use super::super::types::ScriptDeviceAction;
use super::super::*;
use crate::renderer_protocol::{
    DeviceAction, DeviceRequest, DeviceUpdate, DocumentId, MAX_DEVICE_PAYLOAD_BYTES,
};

const MAX_DEVICE_ACTIONS_PER_TASK: usize = 256;

pub(super) fn dispatch(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let secure = state.document_origin.is_potentially_trustworthy();
    if operation == "deviceContext" {
        // Permissions Policy cannot delegate devices to a frame yet, so a frame has the
        // interfaces and is refused.
        let context = match (secure, state.embedded) {
            (false, _) => "none",
            (true, true) => "frame",
            (true, false) => "top",
        };
        return Ok(Some(js_string(context.to_string())));
    }
    if operation != "deviceRequest" {
        return Ok(None);
    }
    if !secure || state.embedded {
        return Err(JsNativeError::typ()
            .with_message("Devices require a secure top-level document")
            .into());
    }
    if state.pending_device_actions.len() >= MAX_DEVICE_ACTIONS_PER_TASK {
        return Err(JsNativeError::range()
            .with_message("Device task queue limit exceeded")
            .into());
    }
    let payload = argument_string(args, 1)?;
    if payload.len() > MAX_DEVICE_PAYLOAD_BYTES {
        return Err(JsNativeError::range()
            .with_message("The device request exceeds the browser limit")
            .into());
    }
    let action: DeviceAction = serde_json::from_str(&payload)
        .map_err(|_| JsNativeError::typ().with_message("Invalid device request"))?;
    let mut request = DeviceRequest {
        document: DocumentId::new(1).expect("nonzero protocol document"),
        request_id: 1,
        client: state.fetch_client,
        action,
    };
    request.validate().map_err(|_| {
        JsNativeError::typ().with_message("The device request exceeds the browser limits")
    })?;
    request.request_id = u64::from(
        state
            .fetch_identifiers
            .borrow_mut()
            .allocate(state.document.id())?,
    );
    state.pending_device_actions.push(ScriptDeviceAction {
        request_id: request.request_id,
        client: request.client,
        action: request.action,
    });
    Ok(Some(JsValue::from(request.request_id as u32)))
}

pub(in crate::engine::script) fn deliver_event(
    context: &mut Context,
    update: &DeviceUpdate,
) -> JsResult<()> {
    let payload = serde_json::json!({ "id": update.request_id, "reply": update.reply });
    context.call_global("__receiveDeviceUpdate", &[js_string(payload.to_string())])?;
    context.run_jobs()
}
