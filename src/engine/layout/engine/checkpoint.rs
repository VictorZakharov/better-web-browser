//! Takes back a block's layout before it is laid out again with something it has settled: which
//! scrollbars it shows, or how tall its padding box is.
use super::*;

/// What the layout of a block adds to, as it was before.
pub(in crate::engine::layout) struct LayoutCheckpoint {
    items: usize,
    nodes: usize,
    flow_starts: usize,
    floats: block::floats::FloatContext,
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(in crate::engine::layout) fn layout_checkpoint(&self) -> LayoutCheckpoint {
        LayoutCheckpoint {
            items: self.output.items.len(),
            nodes: self.output.node_paint_order.len(),
            flow_starts: self.positioned_flow_scopes.last().map_or(0, Vec::len),
            floats: self.floats.clone(),
        }
    }

    /// Forgets the layout of `node` since `before`.
    pub(in crate::engine::layout) fn roll_back_layout(
        &mut self,
        node: &NodeRef,
        before: &LayoutCheckpoint,
    ) {
        self.output.items.truncate(before.items);
        self.output.node_paint_order.truncate(before.nodes);
        if let Some(flow) = self.positioned_flow_scopes.last_mut() {
            flow.truncate(before.flow_starts);
        }
        self.floats = before.floats.clone();
        for child in Node::composed_descendants(node) {
            self.output.transformed.remove(child.id());
            std::sync::Arc::make_mut(&mut self.output.fragments).remove(child.id());
            self.output.node_bounds.remove(&child.id());
            self.output.resize_boxes.remove(&child.id());
            self.output.scroll_boxes.remove(&child.id());
        }
    }
}
