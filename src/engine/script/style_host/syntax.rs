//! CSS syntax checks, normalization and interpolation that need no document.
use super::*;
use crate::engine::css::{self, supports, transform};

/// Operations on one text argument.
pub(super) fn text_call(operation: &str, args: &[JsValue]) -> JsResult<Option<JsValue>> {
    let answer: fn(&str) -> JsValue = match operation {
        "cssPropertySupported" => |property| JsValue::from(supports::supports_property(property)),
        "cssSupports" => |condition| JsValue::from(supports::supports_matches(condition)),
        "cssSupportsConditionValid" => {
            |condition| JsValue::from(supports::supports_condition_valid(condition))
        }
        "normalizeCssColor" => normalize_css_color,
        "normalizeCssEasing" => {
            |value| css::normalize_easing(value).map_or(JsValue::null(), JsValue::from)
        }
        _ => return Ok(None),
    };
    Ok(Some(answer(&argument_string(args, 1)?)))
}

pub(super) fn interpolation_call(operation: &str, args: &[JsValue]) -> JsResult<Option<JsValue>> {
    let interpolate: fn(&str, &str, f64) -> Option<String> = match operation {
        "interpolateCssTransform" => transform::interpolate,
        "interpolateCssClipPath" => css::clip_path::interpolate,
        "interpolateCssTranslate" => transform::individual::interpolate,
        "interpolateCssScale" => transform::individual_linear::interpolate_scale,
        "interpolateCssRotate" => transform::individual_linear::interpolate_rotate,
        _ => return Ok(None),
    };
    let from = argument_string(args, 1)?;
    let to = argument_string(args, 2)?;
    let progress = args.get(3).and_then(JsValue::as_number).unwrap_or(f64::NAN);
    let value = interpolate(&from, &to, progress);
    Ok(Some(value.map_or(JsValue::null(), JsValue::from)))
}
