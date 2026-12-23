//! Which nodes can need another look after a refresh. Web font requests and inline SVG images
//! are derived from text, markup and styles, so a frame that moved one element does not have to
//! collect them from the whole document again.

use super::super::Page;
use super::super::render_visibility::suppressed;
use crate::engine::css::StyleSet;
use crate::engine::dom::{Node, NodeId, NodeRef};
use crate::engine::font::WebFontFace;
use crate::engine::invalidation::RenderInvalidation;
use std::collections::HashSet;

/// Beyond this many changed nodes one walk of the document is cheaper than one per node.
const MAX_CHANGED_NODES: usize = 64;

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
        (changed.bounded && unchanged_fonts).then(|| self.dom.find_nodes_in_order(&changed.nodes))
    }
}

/// The SVG elements above, among and below `changed`. An inline SVG image that is not one of them
/// draws what it drew before, unless it draws elements outside itself.
pub(super) fn touched_svg_elements(changed: &[NodeRef]) -> HashSet<NodeId> {
    changed
        .iter()
        .flat_map(|node| {
            std::iter::successors(Some(node.clone()), |node| node.shadow_including_parent())
                .chain(Node::shadow_including_descendants(node))
        })
        .filter(|node| node.namespace_uri() == Some("http://www.w3.org/2000/svg"))
        .map(|node| node.id())
        .collect()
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
