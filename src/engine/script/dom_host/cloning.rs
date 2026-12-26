//! `Node.cloneNode` and `Document.importNode`.

use super::*;

pub(super) fn clone_node(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let source = state
        .node(argument_id(args, 1))
        .filter(|node| !matches!(node.data, NodeData::ShadowRoot(_)));
    let deep = args.get(2).and_then(JsValue::as_boolean).unwrap_or(false);
    if let Some(source) = source.as_ref() {
        let is_document = state
            .document_for(source)
            .is_some_and(|owner| owner.id() == source.id());
        state.ensure_node_capacity(
            clone_size(source, deep).saturating_add(usize::from(is_document)),
        )?;
    }
    let clone = source.map(|source| {
        let owner = state.document_for(&source);
        let is_document = owner
            .as_ref()
            .is_some_and(|document| document.id() == source.id());
        if is_document {
            clone_document(state, &source, deep)
        } else {
            let owner = owner.unwrap_or_else(|| source.clone());
            let clone = Node::clone_for(&owner, &source, deep);
            state.register_subtree(&clone);
            clone
        }
    });
    Ok(JsValue::from(
        clone.map(|node| state.id_for(&node)).unwrap_or_default(),
    ))
}

/// Clones a document with its URL, content type and quirks mode.
fn clone_document(state: &mut HostState, source: &NodeRef, deep: bool) -> NodeRef {
    let html = state.is_html_document_for(source);
    let clone = Node::clone_document(source, deep);
    state.register_document(clone.clone(), html);
    let metadata = state
        .documents
        .borrow()
        .document_metadata
        .get(&source.id())
        .cloned();
    if let Some(metadata) = metadata {
        state
            .documents
            .borrow_mut()
            .document_metadata
            .insert(clone.id(), metadata);
    }
    clone
}

pub(super) fn import_node(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let owner = state.node(argument_id(args, 1));
    let source = state
        .node(argument_id(args, 2))
        .filter(|node| !matches!(node.data, NodeData::ShadowRoot(_)));
    let deep = args.get(3).and_then(JsValue::as_boolean).unwrap_or(false);
    if let Some(source) = source.as_ref() {
        state.ensure_node_capacity(clone_size(source, deep))?;
    }
    let clone = owner.zip(source).and_then(|(owner, source)| {
        if matches!(source.data, NodeData::Document)
            && state
                .document_for(&source)
                .is_some_and(|document| document.id() == source.id())
        {
            return None;
        }
        Some(Node::clone_for(&owner, &source, deep))
    });
    if let Some(clone) = clone.as_ref() {
        state.register_subtree(clone);
    }
    Ok(JsValue::from(
        clone.map(|node| state.id_for(&node)).unwrap_or_default(),
    ))
}
