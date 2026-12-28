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
pub(super) use routes::{Handler, Routes, first_answer};
pub(super) fn dispatch_host_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<JsValue> {
    routes::dispatch(operation, args, state)?.ok_or_else(|| {
        JsNativeError::typ()
            .with_message(format!("unsupported browser host operation: {operation}"))
            .into()
    })
}

/// The browsing context's name, cookies and console.
fn browsing_context_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "windowName" => js_string(state.browsing_context_name.borrow().clone()),
        "setWindowName" => {
            *state.browsing_context_name.borrow_mut() = argument_string(args, 1)?;
            JsValue::undefined()
        }
        "cookieGet" => js_string(state.cookie_header()),
        "cookieSet" => {
            state.set_cookie(argument_string(args, 1)?);
            JsValue::undefined()
        }
        "console" => {
            log_to_console(args, state)?;
            JsValue::undefined()
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}

fn log_to_console(args: &[JsValue], state: &mut HostState) -> JsResult<()> {
    let level = argument_string(args, 1)?;
    let message = argument_string(args, 2)?;
    state.console.push(format!("{level}: {message}"));
    Ok(())
}

/// The host of the document's origin, or nothing for an opaque origin.
fn document_domain(state: &HostState) -> String {
    crate::fetch::FetchUrl::parse(&state.document_origin.serialize())
        .ok()
        .and_then(|url| url.parsed().map(|parsed| parsed.host.to_ascii_lowercase()))
        .unwrap_or_default()
}

/// The user agent, and the URLs and origin that script resolves against.
fn environment_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "resolveUrl" => js_string(state.resolved_url(&argument_string(args, 1)?)),
        "userAgent" => js_string(crate::branding::renderer_user_agent().to_string()),
        "apiBaseUrl" => js_string(state.script_base_url()),
        "apiOriginUrl" => js_string(
            state
                .inherited_url
                .as_ref()
                .unwrap_or(&state.document_url)
                .clone(),
        ),
        "documentOrigin" => js_string(state.document_origin.serialize()),
        "documentDomain" => js_string(document_domain(state)),
        "mayUseDocumentDomain" => {
            let requested = argument_string(args, 1)?.to_ascii_lowercase();
            let domain = document_domain(state);
            JsValue::from(crate::fetch::is_registrable_suffix_or_equal(
                &requested, &domain,
            ))
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}
