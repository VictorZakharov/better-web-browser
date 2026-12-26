//! Script bridge for browser-owned pre-capture media-device presence.

use super::super::binding_helpers::{argument_id, js_string};
use super::super::types::ScriptMediaDeviceAction;
use super::super::*;
use crate::renderer_protocol::{
    MediaCaptureAction, MediaCaptureEvent, MediaCaptureRequest, MediaCaptureUpdate,
    MediaDeviceResult, MediaDeviceUpdate,
};

const MAX_MEDIA_DEVICE_ACTIONS_PER_TASK: usize = 64;
// The browser admits at most eight simultaneous captures with at most two tracks each.
// Keep enough reserved room for every Stop even if enumeration fills the request queue.
const MAX_MEDIA_DEVICE_STOPS_PER_TASK: usize = 16;

pub(super) fn dispatch(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "mediaCaptureActivated" => JsValue::from(state.user_input_active),
        "mediaDevicesAvailable" => {
            JsValue::from(state.document_origin.is_potentially_trustworthy())
        }
        "mediaStreamPlay" => play_stream(args, state)?,
        "mediaCaptureEnable" => enable_track(args, state)?,
        "mediaCaptureAttach" => attach_capture(args, state)?,
        "mediaCaptureDetach" => detach_capture(args, state)?,
        _ => return device_request_call(operation, args, state),
    };
    Ok(Some(value))
}

fn play_stream(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let node = state
        .node(argument_id(args, 1))
        .ok_or_else(|| JsNativeError::typ().with_message("Invalid media element"))?;
    let text = super::super::binding_helpers::argument_string(args, 2)?;
    let tracks: Vec<u64> = serde_json::from_str(&text).unwrap_or_default();
    let volume = args.get(3).and_then(JsValue::as_number).unwrap_or(0.0);
    state.capture.play(node.id(), tracks, volume as f32);
    Ok(JsValue::undefined())
}

/// The capture stream named by the first argument, which this document must own.
fn owned_stream(args: &[JsValue], state: &HostState) -> JsResult<u32> {
    let id = argument_id(args, 1);
    if id == 0 || state.fetch_identifiers.borrow().owner(id) != Some(state.document.id()) {
        return Err(JsNativeError::typ()
            .with_message("Invalid capture stream")
            .into());
    }
    Ok(id)
}

/// The capture stream and the media element that a call connects.
fn stream_and_element(args: &[JsValue], state: &HostState) -> JsResult<(u32, NodeRef)> {
    let id = owned_stream(args, state)?;
    let node = state
        .node(argument_id(args, 2))
        .ok_or_else(|| JsNativeError::typ().with_message("Invalid capture element"))?;
    if !matches!(node.tag_name(), Some("video" | "audio")) {
        return Err(JsNativeError::typ()
            .with_message("Expected media element")
            .into());
    }
    Ok((id, node))
}

fn enable_track(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let id = owned_stream(args, state)?;
    let track_id = argument_id(args, 2);
    if !(1..=2).contains(&track_id) {
        return Err(JsNativeError::range()
            .with_message("Invalid capture track")
            .into());
    }
    state.capture.set_enabled(
        id.into(),
        track_id as u8,
        args.get(3).is_some_and(JsValue::to_boolean),
    );
    if track_id == 1 && !args.get(3).is_some_and(JsValue::to_boolean) {
        for (node, _) in state.capture.video_nodes(id.into()) {
            state.media_images.blacken(node);
        }
    }
    Ok(JsValue::undefined())
}

fn attach_capture(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let (id, node) = stream_and_element(args, state)?;
    if node.tag_name() == Some("video") {
        state
            .capture
            .attach(id.into(), node.id())
            .map_err(|message| JsNativeError::range().with_message(message))?;
    }
    Ok(JsValue::undefined())
}

fn detach_capture(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let (id, node) = stream_and_element(args, state)?;
    state.capture.detach(id.into(), node.id());
    state.media_images.remove(node.id());
    Ok(JsValue::undefined())
}

/// Requests that the browser process answers.
fn device_request_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let action = match operation {
        "mediaDeviceRequest" => None,
        "mediaCaptureStart" => Some(MediaCaptureAction::Start {
            microphone: args.get(1).is_some_and(JsValue::to_boolean),
            camera: args.get(2).is_some_and(JsValue::to_boolean),
        }),
        "mediaCaptureStartDisplay" => Some(MediaCaptureAction::StartDisplay),
        "mediaCaptureStop" => return stop_capture(args, state).map(Some),
        _ => return Ok(None),
    };
    check_request(state, false)?;
    let id = state
        .fetch_identifiers
        .borrow_mut()
        .allocate(state.document.id())?;
    queue_request(id, action, state)?;
    Ok(Some(JsValue::from(id)))
}

fn stop_capture(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    check_request(state, true)?;
    let id = owned_stream(args, state)?;
    let track_id = argument_id(args, 2);
    if track_id > 2 {
        return Err(JsNativeError::range()
            .with_message("Invalid capture track")
            .into());
    }
    let action = MediaCaptureAction::Stop {
        track_id: track_id as u8,
    };
    queue_request(id, Some(action), state)?;
    if track_id <= 1 {
        state.capture.end_track(u64::from(id), 1);
    }
    Ok(JsValue::from(id))
}

fn check_request(state: &HostState, stop: bool) -> JsResult<()> {
    if !state.document_origin.is_potentially_trustworthy() {
        return Err(JsNativeError::typ()
            .with_message("MediaDevices requires a secure context")
            .into());
    }
    let pending_stops = state
        .pending_media_device_actions
        .iter()
        .filter(|action| matches!(action.capture, Some(MediaCaptureAction::Stop { .. })))
        .count();
    let limit_reached = if stop {
        pending_stops >= MAX_MEDIA_DEVICE_STOPS_PER_TASK
    } else {
        state.pending_media_device_actions.len() - pending_stops
            >= MAX_MEDIA_DEVICE_ACTIONS_PER_TASK
    };
    if limit_reached {
        return Err(JsNativeError::range()
            .with_message("Media-device task queue limit exceeded")
            .into());
    }
    Ok(())
}

fn queue_request(
    id: u32,
    capture: Option<MediaCaptureAction>,
    state: &mut HostState,
) -> JsResult<()> {
    if let Some(action) = capture {
        MediaCaptureRequest {
            document: crate::renderer_protocol::DocumentId::new(1).expect("nonzero document"),
            request_id: u64::from(id),
            client: state.fetch_client,
            action,
        }
        .validate()
        .map_err(|error| JsNativeError::typ().with_message(error.to_string()))?;
    }
    state
        .pending_media_device_actions
        .push(ScriptMediaDeviceAction {
            request_id: u64::from(id),
            client: state.fetch_client,
            capture,
        });
    Ok(())
}

pub(in crate::engine::script) fn deliver_capture_event(
    context: &mut Context,
    update: &MediaCaptureUpdate,
) -> JsResult<()> {
    let event = match update.event {
        MediaCaptureEvent::Started { camera, microphone } => serde_json::json!({
            "id": update.request_id, "kind": "started", "camera": camera,
            "microphone": microphone,
        }),
        MediaCaptureEvent::TrackEnded { track_id } => serde_json::json!({
            "id": update.request_id, "kind": "trackEnded", "trackId": track_id,
        }),
        MediaCaptureEvent::Ended => serde_json::json!({
            "id": update.request_id, "kind": "ended",
        }),
        MediaCaptureEvent::Error(error) => {
            let name = match error {
                crate::renderer_protocol::MediaCaptureError::NotAllowed => "NotAllowedError",
                crate::renderer_protocol::MediaCaptureError::NotFound => "NotFoundError",
                crate::renderer_protocol::MediaCaptureError::NotReadable => "NotReadableError",
                crate::renderer_protocol::MediaCaptureError::Abort => "AbortError",
            };
            serde_json::json!({ "id": update.request_id, "kind": "error", "error": name })
        }
    };
    context.call_private_hook(
        "__receiveMediaCaptureUpdate",
        &[js_string(event.to_string())],
    )?;
    context.run_jobs()
}

pub(in crate::engine::script) fn deliver_event(
    context: &mut Context,
    update: &MediaDeviceUpdate,
) -> JsResult<()> {
    let event = match update.result {
        MediaDeviceResult::Presence { microphone, camera } => serde_json::json!({
            "id": update.request_id, "microphone": microphone, "camera": camera,
        }),
        MediaDeviceResult::Error(error) => {
            let (name, message) = match error {
                crate::renderer_protocol::MediaDeviceError::NotAllowed => {
                    ("NotAllowedError", "Media device enumeration is not allowed")
                }
                crate::renderer_protocol::MediaDeviceError::NotReadable => {
                    ("NotReadableError", "Media device enumeration failed")
                }
            };
            serde_json::json!({ "id": update.request_id, "error": name, "message": message })
        }
    };
    context.call_global(
        "__receiveMediaDeviceUpdate",
        &[js_string(event.to_string())],
    )?;
    context.run_jobs()
}
