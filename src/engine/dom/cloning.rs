//! Document construction and ownership-aware node cloning.

use super::mutation::append_node;
use super::node::{ElementData, Node, NodeData, NodeIdAllocator, NodeRef};
use std::cell::RefCell;
use std::rc::Rc;

impl Node {
    pub fn create_document() -> NodeRef {
        Self::new(NodeData::Document)
    }

    pub fn clone_document(source: &NodeRef, deep: bool) -> NodeRef {
        let clone = Self::create_document();
        if deep {
            clone_children(&clone, source);
        }
        clone
    }

    pub fn clone_for(owner: &NodeRef, source: &NodeRef, deep: bool) -> NodeRef {
        clone_in(Rc::clone(&owner.identity), source, deep)
    }
}

fn clone_in(identity: Rc<NodeIdAllocator>, source: &NodeRef, deep: bool) -> NodeRef {
    let data = match &source.data {
        NodeData::Document => NodeData::Document,
        NodeData::ShadowRoot(_) => NodeData::Document,
        NodeData::Doctype {
            name,
            public_id,
            system_id,
        } => NodeData::Doctype {
            name: name.clone(),
            public_id: public_id.clone(),
            system_id: system_id.clone(),
        },
        NodeData::Text(text) => NodeData::Text(RefCell::new(text.borrow().clone())),
        NodeData::Cdata(text) => NodeData::Cdata(RefCell::new(text.borrow().clone())),
        NodeData::Comment(contents) => NodeData::Comment(contents.clone()),
        NodeData::ProcessingInstruction { target, contents } => NodeData::ProcessingInstruction {
            target: target.clone(),
            contents: contents.clone(),
        },
        NodeData::Element(element) => NodeData::Element(ElementData {
            name: element.name.clone(),
            attrs: RefCell::new(element.attrs.borrow().clone()),
            animation_style: RefCell::new(None),
            transition_style: RefCell::new(None),
            composited_effects: RefCell::new(None),
            template_contents: RefCell::new(
                element
                    .template_contents
                    .borrow()
                    .as_ref()
                    .map(|_| Node::new_in(Rc::clone(&identity), NodeData::Document)),
            ),
            // The clonable shadow root is attached after the light-tree copy is constructed.
            shadow_root: RefCell::new(None),
            mathml_annotation_xml_integration_point: element
                .mathml_annotation_xml_integration_point,
            fullscreen: std::cell::Cell::new(false),
            popover_order: std::cell::Cell::new(0),
            class_tokens: Default::default(),
            hovered: std::cell::Cell::new(false),
            focused: std::cell::Cell::new(false),
            focus_within: std::cell::Cell::new(false),
            input_state: std::cell::Cell::new(element.input_state.get()),
            control_state: RefCell::new(None),
            // HTML cloning copies already-started, but not the original force-async flag.
            script_force_async: std::cell::Cell::new(source.attr("async").is_none()),
            script_started: std::cell::Cell::new(element.script_started.get()),
            script_parser_inserted: std::cell::Cell::new(false),
            object_navigable: std::cell::Cell::new(None),
        }),
    };
    let clone = Node::new_in(identity, data);
    if deep {
        clone_children(&clone, source);
        clone_template_contents(&clone, source);
    }
    clone_shadow_tree(&clone, source);
    source.propagate_clone_state(&clone);
    clone
}

fn clone_shadow_tree(target: &NodeRef, source: &NodeRef) {
    let Some(shadow) = source.shadow_root() else {
        return;
    };
    let NodeData::ShadowRoot(data) = &shadow.data else {
        return;
    };
    if !data.clonable {
        return;
    }
    // https://dom.spec.whatwg.org/#concept-node-clone
    // A clonable shadow tree is copied with all of its children even for cloneNode(false).
    // The host retains its own light-tree depth choice, and recursive cloning handles
    // nested hosts with clonable (or deliberately non-clonable) shadow roots.
    let copied = Node::attach_shadow_with_assignment(
        target,
        data.mode,
        data.delegates_focus,
        data.serializable,
        data.clonable,
        data.manual_slot_assignment,
    )
    .expect("a newly cloned host must not already have a shadow root");
    if let NodeData::ShadowRoot(copied_data) = &copied.data {
        copied_data.declarative.set(data.declarative.get());
        copied_data
            .registry_is_global
            .set(data.registry_is_global.get());
        copied_data
            .registry_is_null
            .set(data.registry_is_null.get());
        copied_data
            .keep_registry_null
            .set(data.keep_registry_null.get());
    }
    clone_children(&copied, &shadow);
}

fn clone_children(target: &NodeRef, source: &NodeRef) {
    for child in source.children.borrow().iter() {
        append_node(target, clone_in(Rc::clone(&target.identity), child, true));
    }
}

fn clone_template_contents(target: &NodeRef, source: &NodeRef) {
    let Some(source_contents) = source
        .element()
        .and_then(|element| element.template_contents.borrow().clone())
    else {
        return;
    };
    let Some(target_contents) = target
        .element()
        .and_then(|element| element.template_contents.borrow().clone())
    else {
        return;
    };
    clone_children(&target_contents, &source_contents);
}

#[cfg(test)]
mod tests;
