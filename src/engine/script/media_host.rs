//! HTMLMediaElement requests are settled only after renderer-owned playback state changes.

use super::binding_helpers::argument_id;
use super::*;
pub(super) mod capabilities;
mod commands;
pub(in crate::engine::script) mod images;

pub(super) fn media_host_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    if let Some(value) = images::dispatch(operation, args, state) {
        return Ok(Some(value));
    }
    if let Some(value) = capabilities::dispatch(operation, args) {
        return Ok(Some(value));
    }
    let value = match operation {
        "mediaCanPlayType" => {
            JsValue::from(crate::media_type::can_play_type(text_argument(args, 1)).to_string())
        }
        "mediaSourceTypeSupported" => JsValue::from(crate::media_type::media_source_supported(
            text_argument(args, 1),
        )),
        "mediaSourceTrackKind" => JsValue::from(
            crate::media_type::media_source_track_kind(text_argument(args, 1)).to_string(),
        ),
        "mediaPlaybackSupported" => JsValue::from(!state.embedded),
        "mediaRequest" => return request(args, state).map(|()| Some(JsValue::undefined())),
        "mediaDiagnostic" => {
            diagnose(args, state);
            JsValue::undefined()
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}

fn text_argument(args: &[JsValue], index: usize) -> &str {
    match args.get(index) {
        Some(JsValue::String(value)) => value.as_str(),
        _ => "",
    }
}

fn media_element(args: &[JsValue], state: &HostState) -> Option<NodeRef> {
    state
        .node(argument_id(args, 1))
        .filter(|node| matches!(node.tag_name(), Some("video" | "audio")))
}

fn diagnose(args: &[JsValue], state: &mut HostState) {
    if media_element(args, state).is_none() {
        return;
    }
    if let Some(JsValue::String(message)) = args.get(2) {
        // Lifecycle failures must survive mutation-heavy callbacks filling the general log.
        if state.diagnostics.len() >= 64 {
            let index = state
                .diagnostics
                .iter()
                .position(|entry| !entry.starts_with("media lifecycle:"))
                .unwrap_or(0);
            state.diagnostics.remove(index);
        }
        state.diagnose(format!(
            "media lifecycle: {}",
            crate::limits::bounded_utf8_prefix(message, 1024).0
        ));
    }
}

/// Queues a playback command. Requests that name no media element or carry unusable data are
/// ignored.
fn request(args: &[JsValue], state: &mut HostState) -> JsResult<()> {
    if state.embedded {
        return Ok(());
    }
    let Some(node) = media_element(args, state) else {
        return Ok(());
    };
    let request_id = args
        .get(2)
        .and_then(JsValue::as_number)
        .filter(|value| value.is_finite() && *value >= 0.0 && *value <= (1_u64 << 53) as f64)
        .map(|value| value as u64)
        .unwrap_or_default();
    let Some(JsValue::String(operation)) = args.get(3) else {
        return Ok(());
    };
    let Some(command) = commands::parse(operation, args)? else {
        return Ok(());
    };
    if matches!(command, ScriptMediaCommand::Reset) {
        // load()/srcObject replacement revokes old pixels synchronously,
        // before the queued decoder reset can be processed by the renderer.
        state.media_images.remove(node.id());
    }
    state.pending_media_actions.push(ScriptMediaAction {
        request_id,
        node: node.id(),
        command,
    });
    Ok(())
}
