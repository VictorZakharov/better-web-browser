//! Text replacement preserves DOM identity and budgets while carrying precise style evidence.
use super::*;

pub(super) fn set(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let contents = argument_string(args, 2)?;
    let node = state.node(argument_id(args, 1));
    let removed = node
        .as_ref()
        .filter(|node| !node.is_character_data())
        .map(|node| node.children.borrow().clone())
        .unwrap_or_default();
    let mut kind = node.as_ref().map_or(MutationKind::CharacterData, |node| {
        replacement_kind(node, &removed)
    });
    if removed.iter().any(subtree_contains_style) {
        kind = MutationKind::Stylesheet;
    }
    if matches!(
        kind,
        MutationKind::ChildList | MutationKind::TextChildren | MutationKind::Stylesheet
    ) {
        enforce_tree_budget(state)?;
    }
    if !contents.is_empty() && node.as_ref().is_some_and(|node| !node.is_character_data()) {
        state.ensure_node_capacity(1)?;
    }
    let changed = node.as_ref().is_some_and(|node| {
        Node::set_text_content(node, &contents);
        state.register_subtree(node);
        true
    });
    if changed {
        record_replacement(state, node.as_ref(), kind, &contents, &removed);
    }
    Ok(JsValue::from(changed))
}

/// What replacing the text of `node` changes, when its children `removed` hold no style sheets.
fn replacement_kind(node: &NodeRef, removed: &[NodeRef]) -> MutationKind<'static> {
    if node.is_character_data() {
        MutationKind::CharacterData
    } else if node.element().is_some()
        && node
            .namespace_uri()
            .is_none_or(|ns| ns == "http://www.w3.org/1999/xhtml")
        && removed.iter().all(|node| node.is_character_data())
    {
        // DOM replace-all still creates a new text node. Do not treat this as
        // CharacterData or reuse the removed node's computed style/identity.
        // https://dom.spec.whatwg.org/#concept-node-string-replace-all
        MutationKind::TextChildren
    } else {
        MutationKind::ChildList
    }
}

fn record_replacement(
    state: &mut HostState,
    node: Option<&NodeRef>,
    kind: MutationKind<'static>,
    contents: &str,
    removed: &[NodeRef],
) {
    for removed in removed {
        state.record_removed_subtree(removed);
    }
    let filled = |text: &str| !text.trim().is_empty();
    if kind == MutationKind::TextChildren
        && filled(contents)
        && removed.iter().any(|node| filled(&node.text_content()))
    {
        state.record_refilled_text(node);
    } else {
        state.record_mutation(node, kind);
    }
    if let Some(node) = node {
        state.diagnose(format!("set textContent on {}", node_label(node)));
    }
}
