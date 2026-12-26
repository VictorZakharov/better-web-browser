//! CSS animation discovery and CSSOM syntax validation share native parsers.
use super::*;
use crate::engine::css::stylesheet::keyframes;

pub(super) fn call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    Ok(Some(match operation {
        "cssAnimationRevision" => JsValue::from(state.css_animation_revision as f64),
        "cssAnimationSnapshot" => state
            .changed_css_animation_snapshot(matches!(args.get(1), Some(JsValue::Boolean(true)))),
        "cssAnimationRendered" => {
            let rendered = state
                .node(argument_id(args, 1))
                .is_some_and(|node| state.css_animation_rendered(&node));
            JsValue::from(rendered)
        }
        "transitionAffectedTargets" => {
            let Some(node) = state.node(argument_id(args, 1)) else {
                return Ok(Some(JsValue::Array(Vec::new())));
            };
            state.transition_affected_targets(
                &node,
                &argument_string(args, 2)?,
                &argument_string(args, 3)?,
            )
        }
        "cssAnimationUnderlying" => css_animation_underlying(args, state)?,
        _ => return Ok(None),
    }))
}

fn css_animation_underlying(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let Some(node) = state.node(argument_id(args, 1)) else {
        return Ok(JsValue::Array(Vec::new()));
    };
    let Some(JsValue::Array(properties)) = args.get(2) else {
        return Ok(JsValue::Array(Vec::new()));
    };
    if properties.len() > 64 {
        return Err(JsNativeError::range()
            .with_message("too many animation properties")
            .into());
    }
    Ok(state.css_animation_underlying(
        &node,
        &properties
            .iter()
            .map(JsValue::string_value)
            .collect::<Vec<_>>(),
    ))
}

/// Operations on the text of a `@keyframes` rule or of one of its parts.
pub(super) fn keyframe_call(operation: &str, args: &[JsValue]) -> JsResult<Option<JsValue>> {
    let answer: fn(String) -> JsValue = match operation {
        "cssKeyframeName" => |text| keyframes::name(&text).map_or(JsValue::null(), JsValue::from),
        "cssKeyframeNameText" => |text| JsValue::from(keyframes::name_text(text)),
        "cssKeyframeOffsets" => {
            |text| keyframes::offsets(&text).map_or(JsValue::null(), keyframe_offsets)
        }
        "cssKeyframeBlock" => {
            |text| keyframes::block(&text).map_or(JsValue::null(), keyframe_block)
        }
        _ => return Ok(None),
    };
    Ok(Some(answer(argument_string(args, 1)?)))
}

fn keyframe_offsets(offsets: Vec<f32>) -> JsValue {
    JsValue::Array(
        offsets
            .into_iter()
            .map(|v| JsValue::from(f64::from(v)))
            .collect(),
    )
}

fn keyframe_block(block: keyframes::KeyframeBlock) -> JsValue {
    JsValue::Array(vec![
        keyframe_offsets(block.offsets),
        JsValue::Array(
            block
                .declarations
                .into_iter()
                .map(|(name, value)| {
                    JsValue::Array(vec![JsValue::from(name), JsValue::from(value)])
                })
                .collect(),
        ),
    ])
}
