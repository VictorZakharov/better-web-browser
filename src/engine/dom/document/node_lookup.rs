//! Finds the nodes that identifiers name.
//!
//! Layout and paint resolve the same scrollports, canvases and fixed boxes on every frame, and
//! invalidation resolves the elements a page keeps changing. Walking a large document for each
//! of those cost more than the work they led to, so nodes seen before are remembered.
use super::Dom;
use crate::engine::dom::node::{Node, NodeData, NodeId, NodeMap, NodeRef, NodeSet};
use std::cell::RefCell;
use std::rc::{Rc, Weak};

/// Belongs to the node allocator, so every `Dom` handle of a document shares it.
#[derive(Debug, Default)]
pub(in crate::engine::dom) struct ResolvedNodes(RefCell<NodeMap<NodeId, Weak<Node>>>);

const MAX_RESOLVED_NODES: usize = 1024;

/// What is known of a node without walking the document.
enum Known {
    InTree(NodeRef),
    /// Dropped, or in a tree that no document or template owns.
    Gone,
    Unknown,
}

impl ResolvedNodes {
    fn remember(&self, node: &NodeRef) {
        let mut nodes = self.0.borrow_mut();
        if nodes.len() >= MAX_RESOLVED_NODES && !nodes.contains_key(&node.id()) {
            nodes.clear();
        }
        nodes.insert(node.id(), Rc::downgrade(node));
    }
}

impl Node {
    /// Makes later lookups of `node` in its document take no walk.
    pub(crate) fn remember(node: &NodeRef) {
        node.identity.resolved_nodes.remember(node);
    }
}

impl Dom {
    /// Resolves an identifier only while its node remains in this document tree.
    /// Detached nodes retain their identity but are deliberately absent until reinserted.
    pub fn find_node(&self, wanted: NodeId) -> Option<NodeRef> {
        match self.known(wanted) {
            Known::InTree(node) => return Some(node),
            Known::Gone => return None,
            Known::Unknown => {}
        }
        let mut found = None;
        self.walk_until(|node| {
            let hit = node.id() == wanted;
            if hit {
                found = Some(node.clone());
            }
            hit
        });
        if let Some(node) = &found {
            self.identity.resolved_nodes.remember(node);
        }
        found
    }

    fn known(&self, wanted: NodeId) -> Known {
        let nodes = self.identity.resolved_nodes.0.borrow();
        let Some(node) = nodes.get(&wanted) else {
            return Known::Unknown;
        };
        let Some(node) = node.upgrade() else {
            return Known::Gone;
        };
        let mut root = node.clone();
        while let Some(parent) = root.parent().or_else(|| root.shadow_host()) {
            root = parent;
        }
        if Rc::ptr_eq(&root, &self.document) {
            Known::InTree(node)
        } else if matches!(root.data, NodeData::Document) {
            // Template contents are in the tree but have no link to their template.
            Known::Unknown
        } else {
            Known::Gone
        }
    }

    /// Resolves each of `wanted` as `find_node` does, in at most one walk of the tree.
    /// Invalidation resolves hundreds of mutation roots per rendering checkpoint, and a walk
    /// per root cost a large article tens of milliseconds.
    pub fn find_nodes(&self, wanted: &[NodeId]) -> NodeMap<NodeId, NodeRef> {
        let mut found = NodeMap::default();
        let mut pending = NodeSet::default();
        for &id in wanted {
            match self.known(id) {
                Known::InTree(node) => {
                    found.insert(id, node);
                }
                Known::Gone => {}
                Known::Unknown => {
                    pending.insert(id);
                }
            }
        }
        if !pending.is_empty() {
            self.walk_until(|node| {
                if pending.remove(&node.id()) {
                    self.identity.resolved_nodes.remember(node);
                    found.insert(node.id(), node.clone());
                }
                pending.is_empty()
            });
        }
        found
    }

    /// `find_nodes` for `wanted` in its order, skipping nodes no longer in the tree.
    pub fn find_nodes_in_order(&self, wanted: &[NodeId]) -> Vec<NodeRef> {
        let mut found = self.find_nodes(wanted);
        wanted.iter().filter_map(|id| found.remove(id)).collect()
    }

    /// Visits the tree, shadow trees and template contents in `find_node` order until
    /// `stop` returns true.
    fn walk_until(&self, mut stop: impl FnMut(&NodeRef) -> bool) {
        let mut stack = vec![self.document.clone()];
        while let Some(node) = stack.pop() {
            if stop(&node) {
                return;
            }
            stack.extend(node.children.borrow().iter().rev().cloned());
            if let Some(shadow) = node.shadow_root() {
                stack.push(shadow);
            }
            if let Some(contents) = node
                .element()
                .and_then(|element| element.template_contents.borrow().clone())
            {
                stack.push(contents);
            }
        }
    }
}
