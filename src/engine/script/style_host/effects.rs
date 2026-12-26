//! Presentation samples of running animations and transitions.
use super::*;

pub(super) fn call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "mayTransitionOnAttribute" => may_transition_on_attribute(args, state)?,
        "setAnimationStyle" => set_effect_style(args, state, Node::set_animation_style)?,
        "setTransitionStyle" => set_effect_style(args, state, Node::set_transition_style)?,
        "setCompositedEffects" => composited_effects::set_composited_effects(args, state),
        _ => return Ok(None),
    };
    Ok(Some(value))
}

fn may_transition_on_attribute(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let node = state.node(argument_id(args, 1));
    let name = argument_string(args, 2)?;
    let next = argument_string(args, 3)?;
    Ok(JsValue::from(node.as_ref().is_some_and(|node| {
        state.transition_rule_candidate(node, &name, &next)
    })))
}

/// Replaces the element's animation or transition declarations through `set`, which tells
/// whether they changed.
fn set_effect_style(
    args: &[JsValue],
    state: &mut HostState,
    set: impl FnOnce(&Node, &str) -> bool,
) -> JsResult<JsValue> {
    let before = state.document.document_mutation_version();
    let node = state.node(argument_id(args, 1));
    let declarations = argument_string(args, 2)?;
    if declarations.len() > 8 * 1024 {
        return Err(JsNativeError::typ()
            .with_message("animation declarations exceed the per-element budget")
            .into());
    }
    if let Some(node) = node
        && set(&node, &declarations)
    {
        state.effect_style_changed(&node, before);
        let revision = state.css_animation_revision;
        state.record_mutation(Some(&node), MutationKind::StyleOverlay);
        // Presentation samples do not change the authored animation list.
        state.css_animation_revision = revision;
    }
    Ok(JsValue::undefined())
}
