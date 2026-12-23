//! Document ownership, parsing entry points, and document-level queries.

use super::budget::enforce;
use super::node::{Node, NodeData, NodeId, NodeIdAllocator, NodeMap, NodeRef, NodeSet};
use crate::limits::{MAX_DOM_NODES, MAX_HTML_INPUT_BYTES, bounded_utf8_prefix};
use html5ever::interface::tree_builder::QuirksMode;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};

#[path = "declarative_shadow.rs"]
mod declarative_shadow;
#[path = "parser_custom_elements.rs"]
mod parser_custom_elements;
#[path = "parser_mutations.rs"]
pub(crate) mod parser_mutations;
#[path = "parser_render_changes.rs"]
pub(crate) mod parser_render_changes;
mod title;
#[path = "tree_sink.rs"]
mod tree_sink;
pub(crate) mod xml;

#[derive(Debug, Clone)]
pub struct Dom {
    pub(super) identity: Rc<NodeIdAllocator>,
    pub document: NodeRef,
    pub errors: RefCell<Vec<String>>,
    pub quirks_mode: Cell<QuirksMode>,
    pub(super) observable_parser: bool,
    /// The HTML parser opts in for navigations and document.write, not fragment or DOMParser input.
    pub(super) allow_declarative_shadow_roots: bool,
    /// Original enum spelling while html5ever evaluates a template start token.
    pub(super) pending_shadowrootmode_spelling: RefCell<Option<String>>,
    /// Detached documents have a null custom-element registry until initialized.
    pub(super) document_registry_is_null: bool,
    pub(crate) parser_mutations: Rc<RefCell<Vec<parser_mutations::ParserMutation>>>,
    pub(super) parser_render_changes: Rc<parser_render_changes::ParserRenderJournal>,
    pub(super) parser_elements: Rc<parser_custom_elements::ParserElements>,
    pub(super) parser_csp_meta: RefCell<VecDeque<NodeRef>>,
    /// Set by a parser insertion that may exceed the depth budget, so that the parser walks the
    /// tree to enforce it (`HtmlParser::enforce_limits`) only after such an insertion.
    pub(super) parser_depth_check: Cell<bool>,
    /// Nodes `find_node` returned before. Layout and paint resolve the same scrollports, canvases
    /// and fixed boxes on every frame.
    pub(super) resolved_nodes: RefCell<NodeMap<NodeId, Weak<Node>>>,
}

const MAX_RESOLVED_NODES: usize = 1024;

impl Default for Dom {
    fn default() -> Self {
        let identity = NodeIdAllocator::new();
        Self::with_identity(identity)
    }
}

impl Dom {
    pub(super) fn with_identity(identity: Rc<NodeIdAllocator>) -> Self {
        Self {
            document: Node::new_in(Rc::clone(&identity), NodeData::Document),
            identity,
            errors: RefCell::new(Vec::new()),
            quirks_mode: Cell::new(QuirksMode::NoQuirks),
            observable_parser: false,
            allow_declarative_shadow_roots: false,
            pending_shadowrootmode_spelling: Default::default(),
            document_registry_is_null: false,
            parser_mutations: Default::default(),
            parser_render_changes: Default::default(),
            parser_elements: Default::default(),
            parser_csp_meta: Default::default(),
            parser_depth_check: Cell::new(false),
            resolved_nodes: RefCell::default(),
        }
    }

    pub(crate) fn from_existing_document(document: NodeRef, quirks_mode: QuirksMode) -> Self {
        Self {
            identity: Rc::clone(&document.identity),
            document,
            errors: RefCell::new(Vec::new()),
            quirks_mode: Cell::new(quirks_mode),
            observable_parser: false,
            allow_declarative_shadow_roots: false,
            pending_shadowrootmode_spelling: Default::default(),
            document_registry_is_null: false,
            parser_mutations: Default::default(),
            parser_render_changes: Default::default(),
            parser_elements: Default::default(),
            parser_csp_meta: Default::default(),
            parser_depth_check: Cell::new(false),
            resolved_nodes: RefCell::default(),
        }
    }
}

pub fn parse(html: &str) -> Dom {
    parse_with_scripting(html, false)
}

pub fn parse_with_scripting(html: &str, scripting_enabled: bool) -> Dom {
    parse_document_with_options(html, scripting_enabled, true, false)
}

/// DOMParser's detached documents do not opt in to declarative shadow roots.
pub(crate) fn parse_detached_html(html: &str) -> Dom {
    parse_document_with_options(html, false, false, true)
}

/// Document.parseHTMLUnsafe creates a detached, scripting-disabled document
/// whose HTML parser explicitly allows declarative shadow roots.
pub(crate) fn parse_detached_html_with_shadow_roots(html: &str) -> Dom {
    parse_document_with_options(html, false, true, true)
}

fn parse_document_with_options(
    html: &str,
    scripting_enabled: bool,
    allow_shadow_roots: bool,
    document_registry_is_null: bool,
) -> Dom {
    let sink = Dom {
        allow_declarative_shadow_roots: allow_shadow_roots,
        document_registry_is_null,
        ..Default::default()
    };
    let identity = Rc::clone(&sink.identity);
    let start_nodes = identity.allocated_nodes();
    let (html, input_truncated) = bounded_utf8_prefix(html, MAX_HTML_INPUT_BYTES);
    let (dom, nodes_truncated) = super::incremental::driver::parse_document_tokens(
        sink,
        html,
        scripting_enabled,
        &identity,
        start_nodes,
    );
    if input_truncated {
        dom.errors.borrow_mut().push(format!(
            "safety limit: HTML input was truncated at {MAX_HTML_INPUT_BYTES} bytes"
        ));
    }
    if nodes_truncated {
        dom.errors.borrow_mut().push(format!(
            "safety limit: HTML parsing stopped at {MAX_DOM_NODES} allocated nodes"
        ));
    }
    let report = enforce(&dom);
    if report.removed_nodes > 0 || report.depth_limited {
        dom.errors.borrow_mut().push(format!(
            "safety limit: DOM was truncated to {MAX_DOM_NODES} nodes and depth {MAX_DOM_DEPTH}",
            MAX_DOM_DEPTH = crate::limits::MAX_DOM_DEPTH,
        ));
    }
    dom
}

pub(super) fn chunk_end(input: &str, start: usize) -> usize {
    let mut end = start.saturating_add(4 * 1024).min(input.len());
    while !input.is_char_boundary(end) {
        end -= 1;
    }
    end
}

impl Dom {
    pub fn mutation_version(&self) -> u64 {
        self.identity.mutation_version.get()
    }

    /// See `Node::document_resource_version`.
    pub(crate) fn resource_version(&self) -> u64 {
        self.document.document_resource_version()
    }

    /// Resolves an identifier only while its node remains in this document tree.
    /// Detached nodes retain their identity but are deliberately absent until reinserted.
    pub fn find_node(&self, wanted: NodeId) -> Option<NodeRef> {
        let known = self.resolved_nodes.borrow().get(&wanted).cloned();
        if let Some(node) = known.and_then(|node| node.upgrade())
            && self.contains(&node)
        {
            return Some(node);
        }
        let found = self.search_node(wanted);
        let mut resolved = self.resolved_nodes.borrow_mut();
        if let Some(node) = &found {
            if resolved.len() >= MAX_RESOLVED_NODES {
                resolved.clear();
            }
            resolved.insert(wanted, Rc::downgrade(node));
        }
        found
    }

    /// Whether `node` is in this document's tree or in a shadow tree of it. Template contents
    /// have no link to their template, so they answer false.
    fn contains(&self, node: &NodeRef) -> bool {
        let mut current = node.clone();
        while let Some(parent) = current.parent().or_else(|| current.shadow_host()) {
            current = parent;
        }
        Rc::ptr_eq(&current, &self.document)
    }

    fn search_node(&self, wanted: NodeId) -> Option<NodeRef> {
        let mut found = None;
        self.walk_until(|node| {
            let hit = node.id() == wanted;
            if hit {
                found = Some(node.clone());
            }
            hit
        });
        found
    }

    /// Resolves each of `wanted` as `find_node` does, in one walk of the tree. Invalidation
    /// resolves hundreds of mutation roots per rendering checkpoint, and a walk per root cost
    /// a large article tens of milliseconds.
    pub fn find_nodes(&self, wanted: &[NodeId]) -> NodeMap<NodeId, NodeRef> {
        let mut pending = wanted.iter().copied().collect::<NodeSet<_>>();
        let mut found = NodeMap::default();
        let mut resolved = self.resolved_nodes.borrow_mut();
        // The same few nodes change frame after frame.
        pending.retain(|id| {
            let Some(node) = resolved.get(id).and_then(|node| node.upgrade()) else {
                return true;
            };
            let missing = !self.contains(&node);
            if !missing {
                found.insert(*id, node);
            }
            missing
        });
        if !pending.is_empty() {
            self.walk_until(|node| {
                if pending.remove(&node.id()) {
                    found.insert(node.id(), node.clone());
                    if resolved.len() >= MAX_RESOLVED_NODES {
                        resolved.clear();
                    }
                    resolved.insert(node.id(), Rc::downgrade(node));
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

    pub fn title(&self) -> String {
        let title = title::document_title(&self.document);
        if title.is_empty() {
            "Untitled page".to_string()
        } else {
            title
        }
    }

    pub fn elements_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = NodeRef> + 'a {
        Node::descendants(&self.document).filter(move |node| node.tag_name() == Some(name))
    }
}
