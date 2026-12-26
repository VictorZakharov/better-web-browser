//! DOM tree and attribute mutation operations exposed through `__hostCall`.

use super::binding_helpers::{append_html_fragment, argument_id, argument_string, node_label};
use super::*;
use crate::limits::MAX_DOM_TREE_MUTATIONS_PER_TASK;
mod scripts;
mod text;

/// Moves nodes, replaces text, and starts scripts that a move connected.
pub(super) fn tree_mutation_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let result = match operation {
        "prepareInsertedScript" => scripts::prepare(args, state),
        "appendChild" => append_child(args, state),
        "insertBefore" => insert_before(args, state),
        "removeChild" => Ok(remove_child(args, state)),
        "remove" => Ok(remove(args, state)),
        "adoptNode" => Ok(adopt_node(args, state)),
        "textSet" => text::set(args, state),
        _ => return Ok(None),
    };
    result.map(Some)
}

/// Writes attributes and parses markup into the tree.
pub(super) fn markup_mutation_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let result = match operation {
        "attrSet" => super::attribute_host::set_attribute(args, state),
        "attrSetNs" => super::attribute_host::set_attribute_ns(args, state, false),
        "attrReplaceNs" => super::attribute_host::set_attribute_ns(args, state, true),
        "attrRemove" => super::attribute_host::remove_attribute(args, state),
        "attrRemoveNs" => super::attribute_host::remove_attribute_ns(args, state),
        "innerHtmlSet" => set_inner_html(args, state),
        "innerHtmlAppend" => append_inner_html(args, state),
        "parseHtmlFragment" => parse_html_fragment(args, state),
        _ => return Ok(None),
    };
    result.map(Some)
}

pub(super) fn enforce_tree_budget_for_operation(
    operation: &str,
    state: &HostState,
) -> JsResult<()> {
    if matches!(
        operation,
        "appendChild"
            | "insertBefore"
            | "removeChild"
            | "remove"
            | "adoptNode"
            | "innerHtmlSet"
            | "innerHtmlAppend"
            | "documentOpen"
            | "parserWriteBegin"
            | "attachShadow"
            | "adoptedStyleSheetsSet"
    ) {
        enforce_tree_budget(state)?;
    }
    Ok(())
}

fn enforce_tree_budget(state: &HostState) -> JsResult<()> {
    if state.task_mutations.tree_total() >= MAX_DOM_TREE_MUTATIONS_PER_TASK {
        return Err(JsNativeError::range()
            .with_message(format!(
                "DOM tree mutation task budget exceeded ({})",
                state.task_mutations.summary()
            ))
            .into());
    }
    Ok(())
}

fn append_child(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let parent = state.node(argument_id(args, 1));
    let child = state.node(argument_id(args, 2));
    let previous_parent = child.as_ref().and_then(|child| child.parent());
    let changed = parent
        .as_ref()
        .zip(child.clone())
        .is_some_and(|(parent, child)| Node::append_child(parent, child));
    if changed {
        if let (Some(parent), Some(child)) = (parent.as_ref(), child.as_ref()) {
            state.adopt_subtree(parent, child);
            state
                .process_inserted_csp_meta(child)
                .map_err(|error| JsNativeError::typ().with_message(error))?;
        }
        let kind = child
            .as_ref()
            .map_or(MutationKind::ChildList, child_list_kind);
        let requires_render = parent
            .as_ref()
            .is_some_and(|parent| state.mutation_requires_render(parent));
        state.record_mutation_with_render(parent.as_ref(), kind, requires_render);
        if let (Some(previous_parent), Some(child)) = (previous_parent.as_ref(), child.as_ref()) {
            state.invalidate_previous_parent(previous_parent, child, kind);
        }
        if let (Some(parent), Some(child)) = (parent.as_ref(), child.as_ref()) {
            state.diagnose(format!(
                "append {} to {}",
                node_label(child),
                node_label(parent)
            ));
        }
    }
    Ok(JsValue::from(if changed {
        child.map(|node| state.id_for(&node)).unwrap_or_default()
    } else {
        0
    }))
}

fn insert_before(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let parent = state.node(argument_id(args, 1));
    let child = state.node(argument_id(args, 2));
    let previous_parent = child.as_ref().and_then(|child| child.parent());
    let reference_id = argument_id(args, 3);
    let changed = if reference_id == 0 {
        parent
            .as_ref()
            .zip(child.clone())
            .is_some_and(|(parent, child)| Node::append_child(parent, child))
    } else {
        parent
            .as_ref()
            .zip(child.clone())
            .zip(state.node(reference_id))
            .is_some_and(|((parent, child), reference)| {
                Node::insert_before(parent, child, &reference)
            })
    };
    if changed {
        if let (Some(parent), Some(child)) = (parent.as_ref(), child.as_ref()) {
            state.adopt_subtree(parent, child);
            state
                .process_inserted_csp_meta(child)
                .map_err(|error| JsNativeError::typ().with_message(error))?;
        }
        let kind = child
            .as_ref()
            .map_or(MutationKind::ChildList, child_list_kind);
        let requires_render = parent
            .as_ref()
            .is_some_and(|parent| state.mutation_requires_render(parent));
        state.record_mutation_with_render(parent.as_ref(), kind, requires_render);
        if let (Some(previous_parent), Some(child)) = (previous_parent.as_ref(), child.as_ref()) {
            state.invalidate_previous_parent(previous_parent, child, kind);
        }
        state.diagnose("insert node before sibling".into());
    }
    Ok(JsValue::from(if changed {
        child.map(|node| state.id_for(&node)).unwrap_or_default()
    } else {
        0
    }))
}

fn remove_child(args: &[JsValue], state: &mut HostState) -> JsValue {
    let parent = state.node(argument_id(args, 1));
    let child = state.node(argument_id(args, 2));
    let requires_render = parent
        .as_ref()
        .is_some_and(|target| state.mutation_requires_render(target));
    let kind = child
        .as_ref()
        .map_or(MutationKind::ChildList, child_list_kind);
    let changed = parent
        .as_ref()
        .zip(child.as_ref())
        .is_some_and(|(parent, child)| Node::remove_child(parent, child));
    if changed {
        if let Some(child) = child.as_ref() {
            state.record_removed_subtree(child);
        }
        state.record_mutation_with_render(parent.as_ref(), kind, requires_render);
        state.diagnose("remove child node".into());
    }
    JsValue::from(changed)
}

fn remove(args: &[JsValue], state: &mut HostState) -> JsValue {
    let node = state.node(argument_id(args, 1));
    let parent = node.as_ref().and_then(|node| node.parent());
    let changed = node.as_ref().is_some_and(|node| node.parent().is_some());
    let requires_render = parent
        .as_ref()
        .is_some_and(|parent| state.mutation_requires_render(parent));
    let kind = node
        .as_ref()
        .map_or(MutationKind::ChildList, child_list_kind);
    if let Some(node) = node.as_ref() {
        Node::remove_from_parent(node);
    }
    if changed {
        if let Some(node) = node.as_ref() {
            state.record_removed_subtree(node);
        }
        state.record_mutation_with_render(parent.as_ref(), kind, requires_render);
        state.diagnose("remove node".into());
    }
    JsValue::from(changed)
}

fn adopt_node(args: &[JsValue], state: &mut HostState) -> JsValue {
    let owner = state.node(argument_id(args, 1));
    let node = state.node(argument_id(args, 2));
    let valid = owner
        .as_ref()
        .zip(node.as_ref())
        .is_some_and(|(owner, node)| {
            matches!(owner.data, NodeData::Document)
                && !(matches!(node.data, NodeData::Document)
                    && state
                        .document_for(node)
                        .is_some_and(|document| document.id() == node.id()))
                && !matches!(node.data, NodeData::ShadowRoot(_))
        });
    if !valid {
        return JsValue::from(0);
    }
    let owner = owner.expect("validated owner");
    let node = node.expect("validated node");
    let parent = node.parent();
    let requires_render = parent
        .as_ref()
        .is_some_and(|parent| state.mutation_requires_render(parent));
    let kind = child_list_kind(&node);
    if let Some(parent) = parent.as_ref() {
        Node::remove_from_parent(&node);
        state.record_removed_subtree(&node);
        state.record_mutation_with_render(Some(parent), kind, requires_render);
        state.diagnose("adopt and detach node".into());
    }
    state.adopt_subtree(&owner, &node);
    JsValue::from(state.id_for(&node))
}

fn set_inner_html(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    mutate_inner_html(args, state, false)
}

fn append_inner_html(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    mutate_inner_html(args, state, true)
}

fn mutate_inner_html(args: &[JsValue], state: &mut HostState, append: bool) -> JsResult<JsValue> {
    let html = argument_string(args, 2)?;
    state.ensure_node_capacity(estimated_markup_nodes(&html))?;
    let node = state.node(argument_id(args, 1));
    let removed = node
        .as_ref()
        .filter(|_| !append)
        .map(|node| node.children.borrow().clone())
        .unwrap_or_default();
    let changed = node.as_ref().is_some_and(|node| {
        if append {
            append_html_fragment(node, &html);
        } else {
            Node::replace_inner_html(node, &html, true);
        }
        state.register_subtree(node);
        true
    });
    if changed {
        if let Some(node) = node.as_ref() {
            state
                .process_inserted_csp_meta(node)
                .map_err(|error| JsNativeError::typ().with_message(error))?;
        }
        for removed in &removed {
            state.record_removed_subtree(removed);
        }
        let kind = markup_change_kind(&removed, node.as_ref());
        state.record_mutation(node.as_ref(), kind);
        if let Some(node) = node {
            let action = if append { "append" } else { "replace" };
            state.diagnose(format!("{action} innerHTML of {}", node_label(&node)));
        }
    }
    Ok(JsValue::from(changed))
}

fn markup_change_kind(removed: &[NodeRef], node: Option<&NodeRef>) -> MutationKind<'static> {
    if removed.iter().any(subtree_contains_style) || node.is_some_and(subtree_contains_style) {
        MutationKind::Stylesheet
    } else {
        MutationKind::ChildList
    }
}

fn parse_html_fragment(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let html = argument_string(args, 2)?;
    state.ensure_node_capacity(estimated_markup_nodes(&html).saturating_add(1))?;
    let Some(context) = state.node(argument_id(args, 1)) else {
        return Ok(JsValue::from(0));
    };
    let fragment = Node::create_document_fragment_for(&context);
    for child in Node::parse_html_fragment(&context, &html, true) {
        let _ = Node::append_child(&fragment, child);
    }
    state.adopt_subtree(&context, &fragment);
    state.register_subtree(&fragment);
    Ok(JsValue::from(state.id_for(&fragment)))
}

pub(super) fn estimated_markup_nodes(html: &str) -> usize {
    // Each markup opener can introduce at most one node, with at most one intervening text node.
    // Overestimation is intentional because the retained realm keeps identities for detached nodes.
    html.bytes()
        .filter(|byte| *byte == b'<')
        .count()
        .saturating_mul(2)
        .saturating_add(1)
        .min(MAX_DOM_NODES.saturating_add(1))
}

fn child_list_kind(root: &NodeRef) -> MutationKind<'static> {
    if subtree_contains_style(root) {
        MutationKind::Stylesheet
    } else {
        MutationKind::ChildList
    }
}

/// Whether moving `root` can add, remove or reorder style sheets: it contains a `<style>`, a
/// `<link>` whose `rel` names `stylesheet` (only those create sheets; MediaWiki puts a
/// `rel=mw-deduplicated-inline-style` link in every templated table cell), or a shadow root
/// with adopted sheets. A later `rel` change rebuilds rules as an attribute mutation.
/// https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet
pub(in crate::engine::script) fn subtree_contains_style(root: &NodeRef) -> bool {
    Node::shadow_including_descendants(root).any(|node| {
        let creates_sheet = match node.tag_name() {
            Some("style") => true,
            Some("link") => node.attr("rel").is_some_and(|rel| {
                rel.split_ascii_whitespace()
                    .any(|token| token.eq_ignore_ascii_case("stylesheet"))
            }),
            _ => false,
        };
        creates_sheet || !node.adopted_stylesheets().is_empty()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_sheet_creating_links_make_a_move_a_stylesheet_mutation() {
        let dom = crate::engine::dom::parse(
            "<table><tr id=dedup><td><link rel=mw-deduplicated-inline-style href=mw-data:x>\
             </td></tr><tr id=icon><td><link rel=icon href=i.png></td></tr>\
             <tr id=sheet><td><link rel='alternate StyleSheet' href=s.css></td></tr>\
             <tr id=style><td><style>td{color:red}</style></td></tr></table>",
        );
        let row = |id: &str| {
            Node::descendants(&dom.document)
                .find(|node| node.attr("id").as_deref() == Some(id))
                .expect("row")
        };
        assert_eq!(child_list_kind(&row("dedup")), MutationKind::ChildList);
        assert_eq!(child_list_kind(&row("icon")), MutationKind::ChildList);
        assert_eq!(child_list_kind(&row("sheet")), MutationKind::Stylesheet);
        assert_eq!(child_list_kind(&row("style")), MutationKind::Stylesheet);
    }
}
