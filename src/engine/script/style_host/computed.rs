//! Computed values read by script.
use super::*;
use crate::engine::css::PseudoElement;

pub(super) fn call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    match operation {
        "computedStyle" => computed_style(args, state).map(Some),
        "computedStyleBatch" => computed_style_batch(args, state).map(Some),
        _ => Ok(None),
    }
}

fn computed_style(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let node = state.node(argument_id(args, 1));
    let property = argument_string(args, 2)?;
    let property = if property.starts_with("--") {
        property
    } else {
        property.to_ascii_lowercase()
    };
    let pseudo_text = argument_string(args, 3)?.trim().to_ascii_lowercase();
    let Some(pseudo) = pseudo_element(&pseudo_text) else {
        return Ok(js_string(String::new()));
    };
    let value = node
        .and_then(|node| match pseudo {
            Some(pseudo) => state.computed_pseudo_style_property(&node, &property, pseudo),
            None => state.computed_style_property(&node, &property),
        })
        .unwrap_or_default();
    Ok(js_string(value))
}

/// The pseudo-element that `getComputedStyle` names: `Some(None)` for the element itself, `None`
/// for text that names no supported pseudo-element.
fn pseudo_element(text: &str) -> Option<Option<PseudoElement>> {
    match text {
        "" => Some(None),
        ":before" | "::before" => Some(Some(PseudoElement::Before)),
        ":after" | "::after" => Some(Some(PseudoElement::After)),
        "::placeholder" => Some(Some(PseudoElement::Placeholder)),
        _ => None,
    }
}

fn computed_style_batch(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let Some(JsValue::Array(properties)) = args.get(2) else {
        return Ok(JsValue::Array(Vec::new()));
    };
    if properties.len() > 64 {
        return Err(JsNativeError::range()
            .with_message("too many computed properties")
            .into());
    }
    let Some(node) = state.node(argument_id(args, 1)) else {
        return Ok(JsValue::Array(Vec::new()));
    };
    let properties = properties
        .iter()
        .map(JsValue::string_value)
        .collect::<Vec<_>>();
    Ok(JsValue::Array(
        state
            .computed_style_properties(&node, &properties)
            .into_iter()
            .map(js_string)
            .collect(),
    ))
}
