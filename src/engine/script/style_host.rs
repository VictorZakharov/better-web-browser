//! CSSOM host operations backed by the engine's computed cascade.

use super::binding_helpers::{argument_id, argument_string, js_string};
use super::*;
mod animations;
mod client_rect;
mod composited_effects;
mod computed;
mod declarations;
mod effects;
mod geometry;
pub(in crate::engine::script) mod intersection;
mod point_query;
mod syntax;

/// Each group owns the operations it names; the most frequent come first.
const HANDLERS: &[super::host_call::Handler] = &[
    |operation, args, _| declarations::pair_call(operation, args),
    computed::call,
    |operation, args, _| declarations::call(operation, args),
    geometry::call,
    effects::call,
    animations::call,
    |operation, args, _| animations::keyframe_call(operation, args),
    |operation, args, _| syntax::text_call(operation, args),
    |operation, args, _| syntax::interpolation_call(operation, args),
];

pub(super) fn style_host_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    super::host_call::first_answer(HANDLERS, operation, args, state)
}

pub(super) fn normalize_css_color(value: &str) -> JsValue {
    let Some(color) = crate::engine::css::parse_color(value) else {
        return js_string(String::new());
    };
    let serialized = if color.alpha == u8::MAX {
        format!("#{:02x}{:02x}{:02x}", color.red, color.green, color.blue)
    } else {
        let alpha = f32::from(color.alpha) / 255.0;
        format!(
            "rgba({}, {}, {}, {})",
            color.red, color.green, color.blue, alpha
        )
    };
    js_string(format!(
        "{serialized}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}",
        color.red, color.green, color.blue, color.alpha
    ))
}
