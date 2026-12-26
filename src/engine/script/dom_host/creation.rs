//! Host operations that create, clone, import and parse nodes and documents.

use super::*;

/// Creates or copies one node for an existing document.
pub(in crate::engine::script) fn node_creation_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let created = match operation {
        "createElement" => create_element(args, state),
        "createElementNS" => create_element_ns(args, state),
        "createText" => create_character_data(args, state, Node::create_text_for),
        "createComment" => create_character_data(args, state, Node::create_comment_for),
        "createDocumentFragment" => create_fragment(args, state),
        "createDocumentType" => create_document_type(args, state),
        "cloneNode" => cloning::clone_node(args, state),
        "importNode" => cloning::import_node(args, state),
        _ => return Ok(None),
    };
    created.map(Some)
}

/// Creates or parses a whole document.
pub(in crate::engine::script) fn document_creation_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let created = match operation {
        "parseDocument" => parse_document(args, state),
        "parseHtmlUnsafeDocument" => {
            parsing::parse_html_unsafe_document(state, &argument_string(args, 1)?)
        }
        "createDocument" => create_xml_document(args, state),
        "createHtmlDocument" => create_html_document(state, &argument_string(args, 1)?),
        _ => return Ok(None),
    };
    created.map(|id| Some(JsValue::from(id)))
}

fn create_xml_document(args: &[JsValue], state: &mut HostState) -> JsResult<u32> {
    let namespace = argument_string(args, 1)?;
    let qualified_name = argument_string(args, 2)?;
    create_document(state, &namespace, &qualified_name)
}

fn parse_document(args: &[JsValue], state: &mut HostState) -> JsResult<u32> {
    let input = argument_string(args, 1)?;
    let kind = argument_string(args, 2)?;
    let response_url = args
        .get(3)
        .filter(|arg| !matches!(arg, JsValue::Undefined))
        .map(|_| argument_string(args, 3))
        .transpose()?;
    parsing::parse_document(state, &input, &kind, response_url.as_deref())
}

/// Registers a new element with its template content, and returns its identifier.
fn registered_id(state: &mut HostState, element: Option<NodeRef>) -> JsValue {
    JsValue::from(
        element
            .map(|node| {
                state.register_subtree(&node);
                state.id_for(&node)
            })
            .unwrap_or_default(),
    )
}

fn node_id(state: &mut HostState, node: Option<NodeRef>) -> JsValue {
    JsValue::from(node.map(|node| state.id_for(&node)).unwrap_or_default())
}

fn create_element(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let owner = state.node(argument_id(args, 1));
    let tag_name = argument_string(args, 2)?;
    state.ensure_node_capacity(1 + usize::from(tag_name.eq_ignore_ascii_case("template")))?;
    let element = owner.map(|owner| {
        Node::create_element_in_document(&owner, &tag_name, state.is_html_document_for(&owner))
    });
    Ok(registered_id(state, element))
}

fn create_element_ns(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let owner = state.node(argument_id(args, 1));
    let namespace = argument_string(args, 2)?;
    let qualified_name = argument_string(args, 3)?;
    state.ensure_node_capacity(1 + usize::from(qualified_name.eq_ignore_ascii_case("template")))?;
    let element =
        owner.map(|owner| Node::create_element_ns_for(&owner, &namespace, &qualified_name));
    Ok(registered_id(state, element))
}

fn create_character_data(
    args: &[JsValue],
    state: &mut HostState,
    create: impl FnOnce(&NodeRef, &str) -> NodeRef,
) -> JsResult<JsValue> {
    let owner = state.node(argument_id(args, 1));
    let contents = argument_string(args, 2)?;
    state.ensure_node_capacity(1)?;
    let node = owner.map(|owner| create(&owner, &contents));
    Ok(node_id(state, node))
}

fn create_fragment(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let owner = state.node(argument_id(args, 1));
    state.ensure_node_capacity(1)?;
    let fragment = owner.map(|owner| Node::create_document_fragment_for(&owner));
    Ok(node_id(state, fragment))
}

fn create_document_type(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let owner = state.node(argument_id(args, 1));
    let name = argument_string(args, 2)?;
    let public_id = argument_string(args, 3)?;
    let system_id = argument_string(args, 4)?;
    state.ensure_node_capacity(1)?;
    let doctype =
        owner.map(|owner| Node::create_doctype_for(&owner, &name, &public_id, &system_id));
    Ok(node_id(state, doctype))
}
