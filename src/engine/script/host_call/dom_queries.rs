//! DOM traversal, selector, focus, and geometry host operations.

use super::*;

pub(in crate::engine::script) fn parent(state: &mut HostState, id: u32) -> u32 {
    let parent = state.node(id).and_then(|node| node.parent());
    parent.map(|node| state.id_for(&node)).unwrap_or_default()
}

/// The first or the last child.
pub(in crate::engine::script) fn end_child(state: &mut HostState, id: u32, first: bool) -> u32 {
    let child = state.node(id).and_then(|node| {
        let children = node.children.borrow();
        if first {
            children.first()
        } else {
            children.last()
        }
        .cloned()
    });
    child.map(|node| state.id_for(&node)).unwrap_or_default()
}

pub(in crate::engine::script) fn query(state: &mut HostState, root: u32, selector: &str) -> u32 {
    let found = state
        .node(root)
        .and_then(|root| query_selector(&root, selector));
    found.map(|node| state.id_for(&node)).unwrap_or_default()
}

pub(in crate::engine::script) fn closest(state: &mut HostState, id: u32, selector: &str) -> u32 {
    let found = state
        .node(id)
        .and_then(|node| closest_matching_element(&node, selector));
    found.map(|node| state.id_for(&node)).unwrap_or_default()
}

pub(in crate::engine::script) fn matches(state: &HostState, id: u32, selector: &str) -> bool {
    state
        .node(id)
        .is_some_and(|node| matches_selector_list(&node, selector))
}

/// Where the shared change counts hold this node's.
pub(in crate::engine::script) fn slot(state: &HostState, id: u32) -> u32 {
    state.node(id).map_or(0, |node| {
        crate::engine::dom::node::change_count::node_slot(node.id())
    })
}

pub(in crate::engine::script) fn is_inclusive_ancestor(
    state: &HostState,
    ancestor: u32,
    node: u32,
) -> bool {
    let Some(ancestor) = state.node(ancestor).map(|node| node.id()) else {
        return false;
    };
    let mut current = state.node(node);
    while let Some(node) = current {
        if node.id() == ancestor {
            return true;
        }
        current = node.parent();
    }
    false
}

/// A node of any document counts, not only of this realm's.
pub(in crate::engine::script) fn is_connected(state: &HostState, id: u32) -> bool {
    let root = state
        .node(id)
        .map(|node| Node::shadow_including_root(&node));
    // Fragments and template contents are stored as documents too.
    super::super::dom_host::node_type(state, root.as_ref()) == 9
}

pub(in crate::engine::script) fn version(state: &HostState, id: u32) -> f64 {
    state
        .node(id)
        .map_or(0.0, |node| node.own_mutation_version() as f64)
}

/// The first child of the document's `<html>` element with one of these names, which is how
/// HTML defines both `document.head` and `document.body`.
/// https://html.spec.whatwg.org/multipage/dom.html#the-body-element-2
fn html_child(state: &mut HostState, document: u32, names: [&str; 2]) -> u32 {
    let is_html = |node: &NodeRef, names: [&str; 2]| {
        node.element().is_some_and(|element| {
            element.name.ns == html5ever::ns!(html) && names.contains(&&*element.name.local)
        })
    };
    let found = state.node(document).and_then(|document| {
        let root = document
            .children
            .borrow()
            .iter()
            .find(|node| node.element().is_some())
            .cloned()?;
        if !is_html(&root, ["html"; 2]) {
            return None;
        }
        let children = root.children.borrow();
        children.iter().find(|node| is_html(node, names)).cloned()
    });
    found.map(|node| state.id_for(&node)).unwrap_or_default()
}

pub(in crate::engine::script) fn document_head(state: &mut HostState, document: u32) -> u32 {
    html_child(state, document, ["head"; 2])
}

pub(in crate::engine::script) fn document_body(state: &mut HostState, document: u32) -> u32 {
    html_child(state, document, ["body", "frameset"])
}

/// Direct relatives of one node.
pub(super) fn tree_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "childCount" => JsValue::from(
            state
                .node(argument_id(args, 1))
                .map_or(0, |node| node.children.borrow().len() as u32),
        ),
        "indexOfChild" => {
            let child = state.node(argument_id(args, 2));
            let index = state
                .node(argument_id(args, 1))
                .zip(child)
                .and_then(|(parent, child)| {
                    parent
                        .children
                        .borrow()
                        .iter()
                        .position(|candidate| candidate.id() == child.id())
                })
                .map_or(-1., |index| index as f64);
            JsValue::Number(index)
        }
        "parent" => {
            let id = argument_id(args, 1);
            JsValue::from(parent(state, id))
        }
        "firstChild" => JsValue::from(end_child(state, argument_id(args, 1), true)),
        "lastChild" => JsValue::from(end_child(state, argument_id(args, 1), false)),
        "nextSibling" => JsValue::from(sibling_id(state, argument_id(args, 1), true)),
        "previousSibling" => JsValue::from(sibling_id(state, argument_id(args, 1), false)),
        _ => return Ok(None),
    };
    Ok(Some(value))
}

/// Lists of relatives, and the relation of two nodes.
pub(super) fn tree_relation_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "documentHead" => JsValue::from(document_head(state, argument_id(args, 1))),
        "documentBody" => JsValue::from(document_body(state, argument_id(args, 1))),
        "isInclusiveAncestor" => {
            let (ancestor, node) = (argument_id(args, 1), argument_id(args, 2));
            JsValue::Boolean(is_inclusive_ancestor(state, ancestor, node))
        }
        "treePosition" => JsValue::from(
            state
                .node(argument_id(args, 1))
                .zip(state.node(argument_id(args, 2)))
                .map_or(0, |(first, second)| tree_position(&first, &second)),
        ),
        "children" => {
            let children = state
                .node(argument_id(args, 1))
                .map(|node| node.children.borrow().clone())
                .unwrap_or_default();
            js_string(join_node_ids(state, &children, false))
        }
        "inclusiveAncestors" => {
            let mut nodes = Vec::new();
            let mut current = state.node(argument_id(args, 1));
            while let Some(node) = current {
                current = node.parent();
                nodes.push(node);
            }
            js_string(join_node_ids(state, &nodes, false))
        }
        "elementChildren" => {
            let children = state
                .node(argument_id(args, 1))
                .map(|node| node.children.borrow().clone())
                .unwrap_or_default();
            js_string(join_node_ids(state, &children, true))
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}

/// The descendants whose qualified name is `name`. HTML elements of an HTML document are found in
/// any letter case, all others only by their exact name.
/// https://dom.spec.whatwg.org/#concept-getelementsbytagname
fn elements_with_tag_name(state: &HostState, root: &NodeRef, name: &str) -> Vec<NodeRef> {
    if name == "*" {
        return query_selector_all(root, name);
    }
    // Letter case does not matter for a plain lower-case name, so the type selector finds it.
    // The selector ignores prefixes, which are part of the qualified name.
    let plain = name.starts_with(|first: char| first.is_ascii_lowercase())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit());
    if plain {
        let mut nodes = query_selector_all(root, name);
        nodes.retain(|node| {
            node.element()
                .is_some_and(|element| element.name.prefix.is_none())
        });
        return nodes;
    }
    let lower_case = name.to_ascii_lowercase();
    let html_document = state.is_html_document_for(root);
    let mut nodes = query_selector_all(root, "*");
    nodes.retain(|node| {
        let html = html_document && node.namespace_uri() == Some("http://www.w3.org/1999/xhtml");
        let wanted = if html { &lower_case } else { name };
        node.qualified_name().as_deref() == Some(wanted)
    });
    nodes
}

pub(super) fn selector_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "query" => JsValue::from(query(
            state,
            argument_id(args, 1),
            &argument_string(args, 2)?,
        )),
        "queryAll" => {
            let selector = argument_string(args, 2)?;
            let nodes = state
                .node(argument_id(args, 1))
                .map(|root| query_selector_all(&root, &selector))
                .unwrap_or_default();
            js_string(join_node_ids(state, &nodes, false))
        }
        "queryTagName" => {
            let name = argument_string(args, 2)?;
            let nodes = state
                .node(argument_id(args, 1))
                .map(|root| elements_with_tag_name(state, &root, &name))
                .unwrap_or_default();
            js_string(join_node_ids(state, &nodes, false))
        }
        "matches" => JsValue::from(matches(
            state,
            argument_id(args, 1),
            &argument_string(args, 2)?,
        )),
        "closest" => JsValue::from(closest(
            state,
            argument_id(args, 1),
            &argument_string(args, 2)?,
        )),
        _ => return Ok(None),
    };
    Ok(Some(value))
}

/// Text, versions, connection, focus and layout of one node.
pub(super) fn node_state_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "textGet" => {
            let value = state
                .node(argument_id(args, 1))
                .map(|node| node.text_content())
                .unwrap_or_default();
            js_string(value)
        }
        // Advances with every change to the node's tree, so script can keep what it derived
        // from the tree until then.
        "treeVersion" => JsValue::Number(
            state
                .node(argument_id(args, 1))
                .map_or(0.0, |node| node.document_mutation_version() as f64),
        ),
        // Advances with every change to the node itself, its attributes included.
        "nodeVersion" => JsValue::Number(version(state, argument_id(args, 1))),
        "nodeSlot" => JsValue::from(slot(state, argument_id(args, 1))),
        "isConnected" => JsValue::Boolean(is_connected(state, argument_id(args, 1))),
        "setFocus" => {
            let next = state
                .node(argument_id(args, 1))
                .filter(|node| node.element().is_some());
            state.set_focus_target(next);
            JsValue::undefined()
        }
        "layoutRect" => layout_rect(args, state, false),
        "layoutBoxRect" => layout_rect(args, state, true),
        _ => return Ok(None),
    };
    Ok(Some(value))
}

/// The rectangle of an element, or of its border box, after bringing layout up to date.
fn layout_rect(args: &[JsValue], state: &mut HostState, border_box: bool) -> JsValue {
    state.flush_layout_for(state.node(argument_id(args, 1)), false);
    let rect = state.node(argument_id(args, 1)).and_then(|node| {
        let mut rect = if border_box {
            state
                .layout_fragments
                .layout_rect(node.id())
                .or_else(|| state.layout_geometry.get(&node.id()).copied())
        } else {
            state.layout_geometry.get(&node.id()).copied()
        }?;
        if border_box && let Some(size) = state.resize_boxes.get(&node.id()) {
            rect.width = size.border_width;
            rect.height = size.border_height;
        }
        Some(rect)
    });
    rect.map_or_else(JsValue::null, |rect| {
        JsValue::Array(vec![
            JsValue::from(rect.x as f64),
            JsValue::from(rect.y as f64),
            JsValue::from(rect.width as f64),
            JsValue::from(rect.height as f64),
        ])
    })
}

/// The `compareDocumentPosition` bits of `first` relative to `second` (DOM Standard steps 7-10)
/// for two distinct nodes of one tree, or 0 when their roots differ. Walks the same parent
/// chains as the script's `parentNode`; the caller handles attributes and disconnected order.
/// https://dom.spec.whatwg.org/#dom-node-comparedocumentposition
fn tree_position(first: &NodeRef, second: &NodeRef) -> u32 {
    const PRECEDING: u32 = 2;
    const FOLLOWING: u32 = 4;
    const CONTAINS: u32 = 8;
    const CONTAINED_BY: u32 = 16;
    if Node::tree_root(first).id() != Node::tree_root(second).id() {
        return 0;
    }
    let path = |node: &NodeRef| {
        let mut nodes = vec![node.clone()];
        while let Some(parent) = nodes.last().and_then(|node| node.parent()) {
            nodes.push(parent);
        }
        nodes.reverse();
        nodes
    };
    let (first_path, second_path) = (path(first), path(second));
    let depth = first_path
        .iter()
        .zip(&second_path)
        .take_while(|(left, right)| left.id() == right.id())
        .count();
    if depth == 0 {
        return 0;
    }
    if depth == first_path.len() {
        return PRECEDING | CONTAINS;
    }
    if depth == second_path.len() {
        return FOLLOWING | CONTAINED_BY;
    }
    let children = first_path[depth - 1].children.borrow();
    let index = |node: &NodeRef| children.iter().position(|child| child.id() == node.id());
    if index(&first_path[depth]) < index(&second_path[depth]) {
        PRECEDING
    } else {
        FOLLOWING
    }
}
