//! DOM identity, construction, and document-query host operations.

use super::binding_helpers::{argument_id, argument_string, join_node_ids, js_string};
use super::*;
mod cloning;
mod construction;
mod creation;
mod equality;
mod metadata;
mod named;
mod parsing;
use construction::{clone_size, create_document, create_html_document, subtree_size};
pub(super) use creation::{document_creation_call, node_creation_call};
pub(in crate::engine::script) use metadata::node_type;
use metadata::{element_qualified_name, node_metadata, node_name};
pub(super) use named::NamedPropertyIndex;
pub(super) use named::named_values;
use named::{named_property_candidates, named_property_names, named_property_nodes};
pub(super) use parsing::DocumentMetadata;

const HTML_NAMESPACE: &str = "http://www.w3.org/1999/xhtml";

/// Markup of a node, and structural equality of two nodes.
pub(super) fn serialization_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "innerHtmlGet" => js_string(
            state
                .node(argument_id(args, 1))
                .map(|node| super::binding_helpers::serialize_children(&node))
                .unwrap_or_default(),
        ),
        "outerHtmlGet" => js_string(
            state
                .node(argument_id(args, 1))
                .map(|node| super::binding_helpers::serialize_html_node(&node))
                .unwrap_or_default(),
        ),
        "xmlSerialize" => {
            let node = state.node(argument_id(args, 1)).ok_or_else(|| {
                JsNativeError::typ().with_message("serializeToString requires a Node")
            })?;
            js_string(super::binding_helpers::serialize_xml_node(&node))
        }
        "nodesEqual" => JsValue::from(
            state
                .node(argument_id(args, 1))
                .zip(state.node(argument_id(args, 2)))
                .is_some_and(|(a, b)| equality::equal(state, &a, &b)),
        ),
        _ => return Ok(None),
    };
    Ok(Some(value))
}

/// What a node is: its type, names, namespace and owner.
pub(super) fn node_identity_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "detachedTreeOf" => JsValue::from(
            state
                .node(argument_id(args, 1))
                .map_or(0, |node| state.detached_trees.tree_of(node.id())),
        ),
        "retainDetachedTree" => {
            state.detached_trees.retain(argument_id(args, 1));
            JsValue::undefined()
        }
        "nodeType" => JsValue::from(node_type(state, state.node(argument_id(args, 1)).as_ref())),
        "nodeName" => js_string(
            state
                .node(argument_id(args, 1))
                .map(|node| node_name(state, &node))
                .unwrap_or_default(),
        ),
        "nodeMetadata" => js_string(
            state
                .node(argument_id(args, 1))
                .map(|node| node_metadata(state, &node))
                .unwrap_or_default(),
        ),
        "tagName" => js_string(
            state
                .node(argument_id(args, 1))
                .map(|node| element_qualified_name(state, &node))
                .unwrap_or_default(),
        ),
        "localName" => state
            .node(argument_id(args, 1))
            .and_then(|node| node.tag_name().map(str::to_string))
            .map_or_else(JsValue::null, js_string),
        "prefix" => state
            .node(argument_id(args, 1))
            .and_then(|node| {
                node.element()
                    .and_then(|element| element.name.prefix.as_ref().map(ToString::to_string))
            })
            .map_or_else(JsValue::null, js_string),
        "namespaceUri" => state
            .node(argument_id(args, 1))
            .and_then(|node| node.namespace_uri().map(str::to_string))
            .map_or_else(JsValue::null, js_string),
        "ownerDocument" => {
            let owner = state.node(argument_id(args, 1)).and_then(|node| {
                state
                    .document_for(&node)
                    .filter(|document| document.id() != node.id())
            });
            JsValue::from(
                owner
                    .map(|document| state.id_for(&document))
                    .unwrap_or_default(),
            )
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}

/// Properties of a document or a document type.
pub(super) fn document_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "documentUrl" => js_string(
            state
                .node(argument_id(args, 1))
                .and_then(|node| {
                    state
                        .documents
                        .borrow()
                        .document_metadata
                        .get(&node.id())
                        .map(|metadata| metadata.url.clone())
                })
                .unwrap_or_else(|| state.document_url.clone()),
        ),
        "documentContentType" => js_string(document_content_type(
            state,
            state.node(argument_id(args, 1)).as_ref(),
        )),

        "isHtmlDocument" => JsValue::from(
            state
                .node(argument_id(args, 1))
                .is_some_and(|node| state.is_html_document_for(&node)),
        ),
        "isPrimaryDocument" => JsValue::from(is_primary_document(state, argument_id(args, 1))),
        "documentCharacterSet" => js_string(document_character_set(state, argument_id(args, 1))),
        "doctype" => {
            let doctype = state.node(argument_id(args, 1)).and_then(|document| {
                document
                    .children
                    .borrow()
                    .iter()
                    .find(|node| matches!(node.data, NodeData::Doctype { .. }))
                    .cloned()
            });
            JsValue::from(doctype.map(|node| state.id_for(&node)).unwrap_or_default())
        }
        "documentTypeMetadata" => js_string(
            state
                .node(argument_id(args, 1))
                .and_then(|node| document_type_identifiers(&node))
                .unwrap_or_default(),
        ),
        _ => return Ok(None),
    };
    Ok(Some(value))
}

fn document_content_type(state: &HostState, node: Option<&NodeRef>) -> String {
    node.map_or_else(
        || "text/html".to_string(),
        |node| {
            state
                .documents
                .borrow()
                .document_metadata
                .get(&node.id())
                .map_or_else(
                    || {
                        if state.is_html_document_for(node) {
                            "text/html"
                        } else {
                            "application/xml"
                        }
                        .to_string()
                    },
                    |metadata| metadata.content_type.clone(),
                )
        },
    )
}

fn is_primary_document(state: &HostState, id: u32) -> bool {
    state
        .node(id)
        .is_some_and(|node| node.id() == state.document.id())
}

fn document_character_set(state: &HostState, id: u32) -> String {
    if is_primary_document(state, id) {
        state.document_character_set.clone()
    } else {
        "UTF-8".to_string()
    }
}

/// The public and the system identifier of a document type.
fn document_type_identifiers(node: &NodeRef) -> Option<String> {
    match &node.data {
        NodeData::Doctype {
            public_id,
            system_id,
            ..
        } => Some(format!("{public_id}\u{1f}{system_id}")),
        _ => None,
    }
}

/// Finds nodes by id or name, and the content of a template.
pub(super) fn lookup_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "document" => {
            let document = state.document.clone();
            JsValue::from(state.id_for(&document))
        }
        "templateContent" => {
            let contents = state.node(argument_id(args, 1)).and_then(|node| {
                node.element()
                    .and_then(|element| element.template_contents.borrow().clone())
            });
            JsValue::from(contents.map(|node| state.id_for(&node)).unwrap_or_default())
        }
        "byId" => {
            let root = state.node(argument_id(args, 1));
            let wanted = argument_string(args, 2)?;
            let node = (!wanted.is_empty())
                .then_some(root)
                .flatten()
                .and_then(|root| Node::descendant_with_id(&root, &wanted));
            JsValue::from(node.map(|node| state.id_for(&node)).unwrap_or_default())
        }
        "namedPropertyNames" => js_string(named_property_names(state)),
        "namedPropertyCandidates" => {
            js_string(named_property_candidates(state, argument_id(args, 1)))
        }
        "namedProperty" => {
            let wanted = argument_string(args, 1)?;
            let nodes = named_property_nodes(state, &wanted);
            js_string(join_node_ids(state, &nodes, false))
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}
