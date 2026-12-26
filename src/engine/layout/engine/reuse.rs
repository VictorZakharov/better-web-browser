//! Layout results that survive from one pass to the next, and when they still hold.
//
// Three kinds of results are retained: intrinsic block-size probes (`probe_cache`), intrinsic
// inline-size contributions (`width_cache`) and laid-out subtrees (`subtree_replay`). Each
// depends only on one box's composed subtree, the arguments it was laid out with, the layout
// environment and the image or scroll inputs it read. A result is reused while:
//
// - the subtree's DOM (`Node::subtree_mutation_version`, which also covers control state,
//   focus and popover changes) and computed styles (`StyleSet` subtree generation) are
//   unchanged, as is the parent's own style, which some boxes consult (flex/grid parents,
//   white-space at the box edges), and the zoom its ancestors apply;
// - every recorded input (`layout_reads`), the viewport among them, reads the same, and the
//   scrollbar size, canvas policy and text measurer epoch match the pass that computed it.
//
// A script layout snapshot of the page also uses the page's results, read-only: its probes and
// widths (`lookup_in_source`) and, in geometry passes, its painted subtrees (`subtree_replay::append`).
//
// Nodes inside shadow trees are not reused: their composed subtree can include slotted light
// DOM whose mutations do not advance the shadow-tree node's version. Results for nodes a
// complete pass neither computed nor reused are dropped at its end, which bounds the cache by
// the live document.
use super::block_measure::MeasureKey;
pub(crate) use super::box_tree::RetainedBoxes;
use super::*;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

/// Everything outside the DOM, styles and recorded reads that a retained result depends on. The
/// viewport is a recorded read (`viewport`), and an element shown full screen changes nothing
/// inside a box but through its styles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ReuseEnvironment {
    pub(super) scrollbar: f32,
    pub(super) canvas_replaced: bool,
    /// Retained results cover the contents of these boxes only if they were wanted then.
    pub(super) wanted_contents: usize,
    pub(super) measurer_epoch: u64,
}

/// How far below its border box a replayed subtree's scrollable overflow reaches, for the
/// retained layout `serial` placed at horizontal position `x`.
#[derive(Clone, Copy, Debug)]
pub(in crate::engine::layout) struct OverflowExtent {
    pub(in crate::engine::layout) serial: u64,
    pub(in crate::engine::layout) x: f32,
    pub(in crate::engine::layout) below_top: f32,
}

/// The DOM and style state of one box's subtree that a retained result was computed from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::engine::layout) struct Inputs {
    dom: u64,
    own: u64,
    subtree: u64,
    parent_own: Option<u64>,
    /// Zoom applied by ancestors scales the box tree's used styles without restyling them.
    zoom: u32,
}

#[derive(Debug, Default)]
pub(crate) struct LayoutReuse {
    environment: Option<ReuseEnvironment>,
    pub(super) probes: crate::engine::dom::node::NodeMap<MeasureKey, probe_cache::ProbeEntry>,
    pub(super) widths:
        crate::engine::dom::node::NodeMap<width_cache::WidthKey, width_cache::WidthEntry>,
    pub(super) subtrees:
        crate::engine::dom::node::NodeMap<subtree_replay::SubtreeKey, subtree_replay::SubtreeEntry>,
    /// Scrollable-overflow extents of replayed subtrees; see `scrollable_overflow`.
    pub(in crate::engine::layout) overflow:
        crate::engine::dom::node::NodeMap<NodeId, OverflowExtent>,
    /// Measuring layouts of this pass; see `measured`.
    pub(super) measured:
        crate::engine::dom::node::NodeMap<subtree_replay::SubtreeKey, measured::Measured>,
    pub(super) used: crate::engine::dom::node::NodeSet<NodeId>,
    /// When and from what each node was last laid out as a subtree root; see `subtree_replay`.
    /// Unlike results, this survives an environment change.
    pub(super) sighted: crate::engine::dom::node::NodeMap<NodeId, subtree_replay::Sighting>,
    pub(super) pass: u64,
    /// Reads already confirmed this pass; see `LayoutReads::hold`.
    pub(super) held: viewport::HeldReads,
    /// The results of the page a script layout snapshot copies; see `lookup_in_source`.
    pub(super) source: Weak<RefCell<LayoutReuse>>,
}

impl LayoutReuse {
    /// Results for a script layout snapshot of the page that retains `source`.
    pub(crate) fn replaying(source: &Rc<RefCell<LayoutReuse>>) -> Self {
        Self {
            source: Rc::downgrade(source),
            ..Self::default()
        }
    }

    pub(crate) fn replay_from(&mut self, source: &Rc<RefCell<LayoutReuse>>) {
        self.source = Rc::downgrade(source);
    }

    /// Starts a pass; a different environment invalidates every result.
    pub(super) fn begin_pass(
        &mut self,
        environment: Option<ReuseEnvironment>,
        viewport: (f32, f32),
    ) {
        if self.environment != environment {
            self.probes.clear();
            self.widths.clear();
            self.subtrees.clear();
            self.overflow.clear();
            self.environment = environment;
        }
        self.used.clear();
        self.measured.clear();
        self.held.begin_pass(viewport);
        self.pass += 1;
    }

    /// Drops results for nodes a complete pass neither computed nor reused.
    pub(super) fn finish_pass(&mut self) {
        let used = std::mem::take(&mut self.used);
        self.probes.retain(|key, _| used.contains(&key.node()));
        self.widths.retain(|key, _| used.contains(&key.0));
        self.subtrees.retain(|key, _| used.contains(&key.node));
        self.overflow.retain(|node, _| used.contains(node));
        let pass = self.pass;
        self.sighted.retain(|_, sighting| sighting.last == pass);
    }

    /// Whether results retained in `source` hold for this pass's environment.
    pub(super) fn shares_environment(&self, source: &Self) -> bool {
        self.environment.is_some() && self.environment == source.environment
    }

    /// Looks a result up among those of the page a script layout snapshot copies, when they
    /// hold for this pass's environment. The lookup validates reads against this pass.
    pub(in crate::engine::layout) fn lookup_in_source<T>(
        &mut self,
        lookup: impl FnOnce(&Self, &mut viewport::HeldReads) -> Option<T>,
    ) -> Option<T> {
        let source = self.source.upgrade()?;
        let source = source.try_borrow().ok()?;
        if !self.shares_environment(&source) {
            return None;
        }
        lookup(&source, &mut self.held)
    }

    pub(super) fn keep(&mut self, node: NodeId) {
        self.used.insert(node);
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> (usize, usize) {
        (self.probes.len(), self.subtrees.len())
    }
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    /// The inputs a retained result for `node` must match, or `None` when it cannot be reused.
    pub(super) fn reuse_inputs(&self, node: &NodeRef) -> Option<Inputs> {
        self.page.layout_reuse.borrow().environment?;
        // An anonymous item's leading text node does not record changes to the rest of its run.
        node.element()?;
        if !matches!(Node::tree_root(node).data, NodeData::Document) {
            return None;
        }
        let parent_own = match Node::composed_parent(node) {
            Some(parent) if parent.element().is_some() => {
                Some(self.styles.own_layout_generation(parent.id())?)
            }
            _ => None,
        };
        Some(Inputs {
            dom: node.subtree_mutation_version(),
            own: self.styles.own_layout_generation(node.id())?,
            subtree: self.styles.subtree_layout_generation(node.id())?,
            parent_own,
            zoom: self.styles.get(node).effective_zoom.to_bits(),
        })
    }
}
