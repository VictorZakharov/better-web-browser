//! Fullscreen, media, font, and canvas host calls.

use super::super::canvas_host;
use super::*;

pub(super) fn element_image_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    Ok(canvas_host::element_images::dispatch(
        operation, args, state,
    ))
}

pub(super) fn canvas_environment_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    Ok(match operation {
        "canvasTextEnvironment" => Some(canvas_text_environment::read(args, state)),
        "canvasFilterParse" => Some(canvas_filter_environment::parse(args, state)),
        _ => None,
    })
}

pub(super) fn webgl_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    canvas_host::webgl::dispatch(operation, args, &mut state.webgl)
}

pub(super) fn webgpu_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    canvas_host::webgpu::dispatch(operation, args, &mut state.webgpu)
}

#[cfg(windows)]
pub(super) fn canvas_text_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    canvas_host::text::dispatch_owned(
        operation,
        args,
        &mut state.canvas_text,
        &state.loaded_web_fonts,
    )
}

pub(super) fn canvas_call(
    operation: &str,
    args: &[JsValue],
    _: &mut HostState,
) -> JsResult<Option<JsValue>> {
    canvas_host::canvas_host_call(operation, args)
}

pub(super) fn canvas_presentation_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    Ok(canvas_presentation::dispatch(operation, args, state))
}
