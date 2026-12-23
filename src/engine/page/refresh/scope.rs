//! Which nodes can need another look after a refresh. Web font requests and inline SVG images
//! are derived from text, markup and styles, so a frame that moved one element does not have to
//! collect them from the whole document again.

use super::super::Page;
use super::super::render_visibility::suppressed;
use crate::engine::css::StyleSet;
use crate::engine::dom::{Node, NodeId, NodeRef};
use crate::engine::font::WebFontFace;
use crate::engine::invalidation::RenderInvalidation;
use crate::engine::page::svg::Touched;
use std::collections::HashSet;

/// A list longer than this costs more to keep than one walk of the document saves.
const MAX_CHANGED_NODES: usize = 4096;

/// Changes recorded since the last complete refresh. The default knows of no earlier pass.
#[derive(Debug, Default)]
pub(in crate::engine::page) struct ChangedNodes {
    nodes: Vec<NodeId>,
    /// Everything before the recorded changes was collected, and they are all in `nodes`.
    bounded: bool,
    font_faces: Vec<WebFontFace>,
    loaded_fonts: usize,
}

impl ChangedNodes {
    pub(super) fn record(&mut self, invalidation: &RenderInvalidation, document: NodeId) {
        if !self.bounded {
            return;
        }
        self.nodes.extend(invalidation.affected_roots());
        // A removed drawing leaves nothing below the changed root to find it by.
        self.bounded = !invalidation.rebuild_style_rules
            && !invalidation.is_empty()
            && (invalidation.removed_nodes.is_empty() || invalidation.removals_are_text)
            && !self.nodes.contains(&document);
        self.deduplicate();
    }

    fn deduplicate(&mut self) {
        self.nodes.sort_unstable();
        self.nodes.dedup();
        self.bounded &= self.nodes.len() <= MAX_CHANGED_NODES;
        if !self.bounded {
            self.nodes.clear();
        }
    }
}

impl Page {
    /// Takes the changes of a refresh whose style log is `restyled`. `None` means that the whole
    /// document has to be collected.
    pub(super) fn take_changed_nodes(
        &mut self,
        restyled: Option<&[NodeId]>,
        styles: &StyleSet,
    ) -> Option<Vec<NodeRef>> {
        let mut changed = std::mem::take(&mut self.changed_nodes);
        match restyled {
            Some(restyled) => changed.nodes.extend_from_slice(restyled),
            None => changed.bounded = false,
        }
        changed.deduplicate();
        let font_faces = styles.document_font_faces();
        let unchanged_fonts =
            changed.loaded_fonts == self.fonts.len() && changed.font_faces == font_faces;
        self.changed_nodes = ChangedNodes {
            nodes: Vec::new(),
            bounded: true,
            font_faces,
            loaded_fonts: self.fonts.len(),
        };
        (changed.bounded && unchanged_fonts)
            .then(|| topmost(self.dom.find_nodes_in_order(&changed.nodes)))
    }
}

/// `nodes` without those below another of them, so that no part of the document is walked twice.
fn topmost(nodes: Vec<NodeRef>) -> Vec<NodeRef> {
    let ids = nodes.iter().map(|node| node.id()).collect::<HashSet<_>>();
    nodes
        .into_iter()
        .filter(|node| {
            !std::iter::successors(node.shadow_including_parent(), |node| {
                node.shadow_including_parent()
            })
            .any(|ancestor| ids.contains(&ancestor.id()))
        })
        .collect()
}

/// What inline SVG images must be checked against after `changed`.
pub(super) fn touched_by(changed: &[NodeRef]) -> Touched {
    let mut touched = Touched {
        svg_elements: HashSet::new(),
        ids: HashSet::new(),
    };
    let mut note = |node: &NodeRef| {
        if node.namespace_uri() == Some("http://www.w3.org/2000/svg") {
            touched.svg_elements.insert(node.id());
        }
    };
    for node in changed {
        std::iter::successors(node.shadow_including_parent(), |node| {
            node.shadow_including_parent()
        })
        .for_each(|node| note(&node));
        Node::shadow_including_descendants(node).for_each(|node| note(&node));
    }
    touched.ids = changed
        .iter()
        .flat_map(Node::shadow_including_descendants)
        .filter_map(|node| node.attr("id"))
        .collect();
    touched
}

/// The changed nodes below which text can be rendered.
pub(in crate::engine::page) fn rendered(changed: Vec<NodeRef>, styles: &StyleSet) -> Vec<NodeRef> {
    changed
        .into_iter()
        .filter(|node| !suppressed(node, styles))
        .collect()
}

#[cfg(test)]
mod tests;
