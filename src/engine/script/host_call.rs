//! Native operations exposed to the JavaScript bootstrap through `__hostCall`.
use super::binding_helpers::*;
use super::*;

mod audio_decode;
mod broadcast_channel;
mod canvas_filter_environment;
mod canvas_presentation;
mod canvas_text_environment;
pub(in crate::engine::script) mod clipboard;
pub(super) mod compression_host;
pub(in crate::engine::script) mod credential;
pub(in crate::engine::script) mod device;
pub(super) mod dom_queries;
pub(in crate::engine::script) mod file_picker;
pub(in crate::engine::script) mod font_host;
pub(in crate::engine::script) mod geolocation;
mod graph_audio;
mod graphics;
pub(in crate::engine::script) mod media_devices;
mod media_recorder;
mod module_completion;
pub(super) mod navigation;
pub(in crate::engine::script) mod notification;
pub(in crate::engine::script) mod permission;
mod popover;
mod protocol_handler;
mod routes;
pub(in crate::engine::script) mod sensor;
pub(in crate::engine::script) mod speech;
mod storage;
mod task_scheduling;
mod text_selection;
mod user_capabilities;
pub(super) use routes::Routes;
pub(super) fn dispatch_host_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<JsValue> {
    if let Some(value) = routes::dispatch(operation, args, state)? {
        return Ok(value);
    }

    match operation {
        "windowName" => Ok(js_string(state.browsing_context_name.borrow().clone())),
        "setWindowName" => {
            *state.browsing_context_name.borrow_mut() = argument_string(args, 1)?;
            Ok(JsValue::undefined())
        }
        "cookieGet" => Ok(js_string(state.cookie_header())),
        "cookieSet" => {
            state.set_cookie(argument_string(args, 1)?);
            Ok(JsValue::undefined())
        }
        "userAgent" => Ok(js_string(
            crate::branding::renderer_user_agent().to_string(),
        )),
        "resolveUrl" => {
            let value = argument_string(args, 1)?;
            Ok(js_string(state.resolved_url(&value)))
        }
        "apiBaseUrl" => Ok(js_string(state.script_base_url())),
        "apiOriginUrl" => Ok(js_string(
            state
                .inherited_url
                .as_ref()
                .unwrap_or(&state.document_url)
                .clone(),
        )),
        "documentOrigin" => Ok(js_string(state.document_origin.serialize())),
        "console" => {
            let level = argument_string(args, 1)?;
            let message = argument_string(args, 2)?;
            state.console.push(format!("{level}: {message}"));
            Ok(JsValue::undefined())
        }
        _ => Err(JsNativeError::typ()
            .with_message(format!("unsupported browser host operation: {operation}"))
            .into()),
    }
}
