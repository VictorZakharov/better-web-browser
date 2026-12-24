//! DOM node identity, data model, read access, and traversal.
mod animation;
mod attributes;
pub(crate) mod change_count;
pub(super) mod checkable;
pub(crate) mod content_navigable;
mod control_decimal;
mod control_input_lifecycle;
pub(crate) mod control_numeric;
pub(crate) mod control_reset;
pub(crate) mod control_select;
pub(crate) mod control_state;
pub(crate) mod control_temporal;
pub(crate) mod control_validity;
pub(crate) mod control_values;
mod control_version;
mod document_base;
mod focus;
mod identified_elements;
mod named_elements;
pub(super) use named_elements::count_element_link;
mod node_map;
mod popover;
mod resource_version;
pub(crate) mod stylesheets;
mod walk;

use crate::engine::AdoptedStyleSheet;
use html5ever::{Attribute, QualName};
pub use node_map::{NodeMap, NodeSet};
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

pub type NodeRef = Rc<Node>;

static NEXT_DOCUMENT_ID: AtomicU64 = AtomicU64::new(1);
/// Elements flagged fullscreen in this process. A flagged element that is dropped keeps its
/// count, so the count can only overstate; zero proves no element is fullscreen.
static FULLSCREEN_ELEMENTS: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShadowRootMode {
    Open,
    Closed,
}

/// A stable, opaque node identity composed of its allocation namespace and local sequence number.
/// The namespace remains stable when DOM adoption changes `ownerDocument`; values are never reused
/// during the process lifetime and can cross an IPC boundary as a `u128`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct NodeId {
    document: u64,
    local: u64,
}

/// Style and layout look nodes up in `NodeId`-keyed maps several times per node and pass; a
/// whole-document relayout performs hundreds of thousands of lookups. Hashing one word instead
/// of both halves cut ~10% from a small-change relayout of a 24k-element article. Equal
/// identifiers still hash equally; distinct ones that collide are told apart by `Eq`.
impl std::hash::Hash for NodeId {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        state.write_u64(self.local ^ self.document.rotate_right(16));
    }
}

impl NodeId {
    pub const fn document(self) -> u64 {
        self.document
    }

    pub const fn local(self) -> u64 {
        self.local
    }

    pub const fn to_wire(self) -> u128 {
        ((self.document as u128) << 64) | self.local as u128
    }

    pub const fn from_wire(encoded: u128) -> Option<Self> {
        let document = (encoded >> 64) as u64;
        let local = encoded as u64;
        if document == 0 || local == 0 {
            None
        } else {
            Some(Self { document, local })
        }
    }
}

#[derive(Debug)]
pub(super) struct NodeIdAllocator {
    pub(super) document: u64,
    next_local: Cell<u64>,
    allocated_nodes: Cell<usize>,
    pub(super) mutation_version: Cell<u64>,
    /// See `Node::document_resource_version`.
    resource_version: Cell<u64>,
    pub(super) parser_observers: Cell<usize>,
    pub(super) parser_old_text_observers: Cell<usize>,
    pub(super) custom_element_names: RefCell<std::collections::HashSet<String>>,
    /// Whether any popover of this document has opened, which is rare: until then finding the
    /// open ones takes no walk of the document.
    pub(super) popover_opened: Cell<bool>,
    /// `Node::first_base_href`'s last answer.
    pub(super) base_href: RefCell<Option<document_base::BaseHref>>,
    pub(super) resolved_nodes: super::document::ResolvedNodes,
}

impl NodeIdAllocator {
    pub(super) fn new() -> Rc<Self> {
        let document = NEXT_DOCUMENT_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
                next.checked_add(1)
            })
            .expect("DOM document identity space exhausted");
        Rc::new(Self {
            document,
            next_local: Cell::new(1),
            allocated_nodes: Cell::new(0),
            mutation_version: Cell::new(0),
            resource_version: Cell::new(0),
            parser_observers: Cell::new(0),
            parser_old_text_observers: Cell::new(0),
            custom_element_names: Default::default(),
            popover_opened: Cell::new(false),
            base_href: RefCell::default(),
            resolved_nodes: Default::default(),
        })
    }

    fn allocate(&self) -> NodeId {
        self.allocated_nodes.set(
            self.allocated_nodes
                .get()
                .checked_add(1)
                .expect("DOM allocation counter exhausted"),
        );
        let local = self.next_local.get();
        self.next_local.set(
            local
                .checked_add(1)
                .expect("DOM node identity space exhausted"),
        );
        NodeId {
            document: self.document,
            local,
        }
    }

    pub(super) fn allocated_nodes(&self) -> usize {
        self.allocated_nodes.get()
    }

    fn bump_mutation_version(&self) -> u64 {
        let version = self
            .mutation_version
            .get()
            .checked_add(1)
            .expect("DOM mutation version space exhausted");
        self.mutation_version.set(version);
        version
    }
}

pub struct Node {
    id: NodeId,
    pub(super) identity: Rc<NodeIdAllocator>,
    subtree_mutation_version: Cell<u64>,
    own_mutation_version: Cell<u64>,
    child_list_version: Cell<u64>,
    pub parent: Cell<Option<Weak<Node>>>,
    pub children: RefCell<Vec<NodeRef>>,
    adopted_stylesheets: RefCell<Vec<AdoptedStyleSheet>>,
    sheet_state: std::cell::OnceCell<Box<RefCell<stylesheets::SheetState>>>,
    pub(super) manual_slot_state: std::cell::OnceCell<RefCell<super::shadow::ManualSlotState>>,
    /// UA scrolling state is not a DOM mutation and is not copied by cloneNode.
    pub(crate) scroll_offset: Cell<(f32, f32)>,
    pub data: NodeData,
}

impl fmt::Debug for Node {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Node")
            .field("id", &self.id)
            .field("data", &self.data)
            .field("children", &self.children)
            .finish()
    }
}

#[derive(Debug)]
pub enum NodeData {
    Document,
    ShadowRoot(ShadowRootData),
    Doctype {
        name: String,
        public_id: String,
        system_id: String,
    },
    Text(RefCell<String>),
    Cdata(RefCell<String>),
    Comment(RefCell<String>),
    ProcessingInstruction {
        target: String,
        contents: RefCell<String>,
    },
    Element(ElementData),
}

#[derive(Debug)]
pub struct ElementData {
    pub name: QualName,
    /// Mutate through `ElementData::attrs_mut`, which keeps `class_tokens` current.
    pub attrs: RefCell<Vec<Attribute>>,
    pub(crate) class_tokens: attributes::ClassTokens,
    /// Web Animations declarations have their own cascade origin, not a style attribute.
    pub(crate) animation_style: RefCell<Option<Box<str>>>,
    pub(crate) transition_style: RefCell<Option<Box<str>>>,
    /// Running effects the browser process samples between frames.
    pub(crate) composited_effects:
        RefCell<Option<std::sync::Arc<crate::engine::css::transform::motion::CompositedEffects>>>,
    pub template_contents: RefCell<Option<NodeRef>>,
    pub shadow_root: RefCell<Option<NodeRef>>,
    pub mathml_annotation_xml_integration_point: bool,
    pub fullscreen: Cell<bool>,
    /// Zero means hidden; positive values order elements in the popover top layer.
    pub popover_order: Cell<u64>,
    pub hovered: Cell<bool>,
    pub focused: Cell<bool>,
    pub focus_within: Cell<bool>,
    pub(crate) input_state: Cell<checkable::InputState>,
    /// Authoritative form-control state (live values, dirtiness, overrides).
    /// Boxed: most elements never use it, and it keeps `NodeData` small.
    pub(crate) control_state: RefCell<Option<Box<control_state::ControlState>>>,
    /// HTML script flags belong to the element, including across adoption and cloning.
    pub(crate) script_force_async: Cell<bool>,
    pub(crate) script_started: Cell<bool>,
    /// HTML's parser-inserted flag, used by CSP3 strict-dynamic script checks.
    pub(crate) script_parser_inserted: Cell<bool>,
    /// An `object` representing its content navigable (rather than its fallback content)
    /// holds the navigable's natural size here.
    pub(crate) object_navigable: Cell<Option<(f32, f32)>>,
}

#[derive(Debug)]
pub struct ShadowRootData {
    pub(super) host: Weak<Node>,
    pub mode: ShadowRootMode,
    pub declarative: Cell<bool>, // Parser-created until attachShadow() reuses it.
    pub registry_is_global: Cell<bool>,
    pub registry_is_null: Cell<bool>,
    pub keep_registry_null: Cell<bool>,
    pub manual_slot_assignment: bool,
    pub delegates_focus: bool,
    pub serializable: bool,
    pub clonable: bool,
}

impl Node {
    pub(super) fn new(data: NodeData) -> NodeRef {
        Self::new_in(NodeIdAllocator::new(), data)
    }

    pub(super) fn new_in(identity: Rc<NodeIdAllocator>, data: NodeData) -> NodeRef {
        if let NodeData::Element(element) = &data {
            document_base::note_element_created(element);
        }
        let id = identity.allocate();
        Rc::new(Self {
            id,
            identity,
            subtree_mutation_version: Cell::new(0),
            own_mutation_version: Cell::new(0),
            child_list_version: Cell::new(0),
            parent: Cell::new(None),
            children: RefCell::new(Vec::new()),
            adopted_stylesheets: RefCell::new(Vec::new()),
            sheet_state: std::cell::OnceCell::new(),
            manual_slot_state: std::cell::OnceCell::new(),
            scroll_offset: Cell::new((0.0, 0.0)),
            data,
        })
    }

    pub(crate) fn adopted_stylesheets(&self) -> Vec<AdoptedStyleSheet> {
        self.adopted_stylesheets.borrow().clone()
    }

    pub(crate) fn set_adopted_stylesheets(&self, stylesheets: Vec<AdoptedStyleSheet>) {
        if *self.adopted_stylesheets.borrow() == stylesheets {
            return;
        }
        *self.adopted_stylesheets.borrow_mut() = stylesheets;
        self.mark_mutated();
    }

    pub fn id(&self) -> NodeId {
        self.id
    }

    pub fn document_mutation_version(&self) -> u64 {
        self.identity.mutation_version.get()
    }

    pub fn subtree_mutation_version(&self) -> u64 {
        self.subtree_mutation_version.get()
    }

    /// The version of the last change to this node itself, not to its descendants.
    pub(crate) fn own_mutation_version(&self) -> u64 {
        self.own_mutation_version.get()
    }

    pub fn child_list_version(&self) -> u64 {
        self.child_list_version.get()
    }

    fn bump_child_list_version(&self) {
        self.child_list_version.set(
            self.child_list_version
                .get()
                .checked_add(1)
                .expect("DOM child-list version space exhausted"),
        );
    }

    /// Bumps the versions of the document, this node and its ancestors.
    fn bump_versions(&self, names_resources: bool) {
        let mut ancestors = Vec::new();
        let mut root_identity = Rc::clone(&self.identity);
        let mut ancestor = self.shadow_including_parent();
        while let Some(node) = ancestor {
            root_identity = Rc::clone(&node.identity);
            ancestor = node.shadow_including_parent();
            ancestors.push(node);
        }
        change_count::count_change(self.id);
        let version = root_identity.bump_mutation_version();
        if names_resources {
            root_identity.resource_version.set(version);
        }
        self.subtree_mutation_version.set(version);
        self.own_mutation_version.set(version);
        for node in ancestors {
            node.subtree_mutation_version.set(version);
        }
    }

    pub fn element(&self) -> Option<&ElementData> {
        match &self.data {
            NodeData::Element(element) => Some(element),
            _ => None,
        }
    }

    pub fn is_fullscreen(&self) -> bool {
        self.element()
            .is_some_and(|element| element.fullscreen.get())
    }

    pub fn set_fullscreen(&self, fullscreen: bool) {
        let Some(element) = self.element() else {
            return;
        };
        if element.fullscreen.replace(fullscreen) != fullscreen {
            if fullscreen {
                FULLSCREEN_ELEMENTS.fetch_add(1, Ordering::Relaxed);
            } else {
                FULLSCREEN_ELEMENTS.fetch_sub(1, Ordering::Relaxed);
            }
            self.mark_mutated();
        }
    }

    /// Whether any element may be fullscreen; `false` only when none is.
    pub fn any_fullscreen_elements() -> bool {
        FULLSCREEN_ELEMENTS.load(Ordering::Relaxed) != 0
    }

    pub fn tag_name(&self) -> Option<&str> {
        self.element().map(|element| element.name.local.as_ref())
    }

    /// Generated pseudo-elements belong to the CSS box tree, not the document tree. Internal
    /// nodes let the existing formatting algorithms share one box implementation while callers
    /// can reliably exclude them from DOM hit testing and script-visible traversal.
    pub(crate) fn is_generated_pseudo(&self) -> bool {
        matches!(
            self.tag_name(),
            Some("breeze-pseudo-before" | "breeze-pseudo-after")
        )
    }

    pub(crate) fn is_generated_pseudo_content(&self) -> bool {
        self.parent()
            .is_some_and(|parent| parent.is_generated_pseudo())
    }

    pub fn qualified_name(&self) -> Option<String> {
        self.element().map(|element| {
            element.name.prefix.as_ref().map_or_else(
                || element.name.local.to_string(),
                |prefix| format!("{prefix}:{}", element.name.local),
            )
        })
    }

    pub fn namespace_uri(&self) -> Option<&str> {
        self.element().map(|element| element.name.ns.as_ref())
    }

    pub fn parent(&self) -> Option<NodeRef> {
        let parent = self.parent.take();
        let upgraded = parent.as_ref().and_then(Weak::upgrade);
        self.parent.set(parent);
        upgraded
    }

    pub fn shadow_host(&self) -> Option<NodeRef> {
        match &self.data {
            NodeData::ShadowRoot(shadow) => shadow.host.upgrade(),
            _ => None,
        }
    }

    pub fn shadow_root(&self) -> Option<NodeRef> {
        self.element()
            .and_then(|element| element.shadow_root.borrow().clone())
    }

    pub fn text_content(&self) -> String {
        if let NodeData::ProcessingInstruction { contents, .. } = &self.data {
            return contents.borrow().clone();
        }
        if let NodeData::Comment(contents) = &self.data {
            return contents.borrow().clone();
        }
        let mut result = String::new();
        self.push_text_content(&mut result);
        result
    }

    fn push_text_content(&self, output: &mut String) {
        if let NodeData::Text(text) | NodeData::Cdata(text) = &self.data {
            output.push_str(&text.borrow());
        }
        for child in self.children.borrow().iter() {
            child.push_text_content(output);
        }
    }

    pub fn descendants(root: &NodeRef) -> Descendants {
        Descendants {
            stack: vec![root.clone()],
        }
    }
}

pub struct Descendants {
    stack: Vec<NodeRef>,
}

impl Iterator for Descendants {
    type Item = NodeRef;

    fn next(&mut self) -> Option<Self::Item> {
        let node = self.stack.pop()?;
        self.stack
            .extend(node.children.borrow().iter().rev().cloned());
        Some(node)
    }
}
