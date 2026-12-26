//! Measures again one out-of-flow box whose own style changed, without laying out the page.
//!
//! Scripts size text by styling a hidden, absolutely positioned element and reading its box,
//! often many times in one task. Such a box is placed from its insets in the initial
//! containing block (CSS Position 3 §2.1) and moves nothing else, so its new geometry replaces
//! the old in the page's. Whatever might reach further takes the ordinary layout.
use super::*;
use crate::engine::invalidation::RenderInvalidation;
use std::sync::Arc;

const MAX_MEMBERS: usize = 256;

/// The page geometry that script reads, lent to a layout flush so it can be updated in place.
#[derive(Debug, Default)]
pub(crate) struct RetainedGeometry {
    pub(crate) node_bounds: crate::engine::dom::node::NodeMap<NodeId, RectF>,
    pub(crate) resize_boxes: crate::engine::dom::node::NodeMap<NodeId, ResizeBox>,
    pub(crate) scroll_boxes: crate::engine::dom::node::NodeMap<NodeId, ScrollBox>,
    pub(crate) fragments: Arc<FragmentGeometry>,
}

/// A detached box that holds everything a style-only invalidation changed.
pub(crate) struct DetachedBox {
    root: NodeRef,
    /// Width, height and style width.
    viewport: [f32; 3],
}

impl DetachedBox {
    /// Finds the box while the page still has the styles its retained geometry was made with.
    pub(crate) fn changed_by(
        page: &Page,
        viewport: [f32; 3],
        invalidation: &RenderInvalidation,
    ) -> Option<Self> {
        if !restyles_only(invalidation)
            || page.has_deferred_styles()
            || (Node::any_fullscreen_elements()
                && Node::shadow_including_descendants(&page.dom.document)
                    .any(|node| node.is_fullscreen()))
        {
            return None;
        }
        let styles = page.cached_style_for_viewport(viewport[2], viewport[1])?;
        // Selectors that read the style attribute could restyle elements outside the box.
        if !styles.can_scope_inline_style_to_target() {
            return None;
        }
        let first = page.dom.find_node(invalidation.affected_roots().next()?)?;
        let root = std::iter::successors(Some(first), Node::composed_parent).find(|node| {
            styles
                .styles
                .get(&node.id())
                .is_some_and(|style| style.position == Position::Absolute)
        })?;
        let detached = Self { root, viewport };
        let members = detached.members()?;
        (detached.stands_alone(page)
            && invalidation
                .affected_roots()
                .all(|id| members.contains(&id)))
        .then_some(detached)
    }

    /// Lays out the box with the page's current styles and replaces its part of `retained`.
    /// Returns false, leaving `retained` as it was, when the page needs an ordinary layout.
    pub(crate) fn measure<M: TextMeasurer>(
        &self,
        page: &Page,
        retained: &mut RetainedGeometry,
        measurer: &mut M,
    ) -> bool {
        let Some(members) = self.members() else {
            return false;
        };
        let [width, height, style_width] = self.viewport;
        let scrolls = std::iter::successors(Some(self.root.clone()), Node::composed_parent)
            .map(|node| node.id())
            .chain(members.iter().copied())
            .any(|id| retained.scroll_boxes.contains_key(&id));
        // A box below the viewport can lengthen the page, before the change or after it.
        let inside = |bounds: &RectF| bounds.bottom() <= height;
        if scrolls
            || !self.stands_alone(page)
            || !members
                .iter()
                .filter_map(|id| retained.node_bounds.get(id))
                .all(inside)
        {
            return false;
        }
        let layer = layout_geometry_for(
            page,
            [width, height, style_width],
            measurer,
            fixed_layers::OutputRequest {
                root: Some(self.root.clone()),
                first_line: retained.fragments.next_line,
                ..fixed_layers::OutputRequest::geometry()
            },
        );
        if !is_plain(&layer)
            || !layer.node_bounds.contains_key(&self.root.id())
            || !layer
                .node_bounds
                .iter()
                .all(|(id, bounds)| members.contains(id) && inside(bounds))
        {
            return false;
        }
        let fragments = Arc::make_mut(&mut retained.fragments);
        for id in &members {
            fragments.remove(*id);
            retained.node_bounds.remove(id);
            retained.resize_boxes.remove(id);
        }
        fragments.extend_subtree(&layer.fragments, 0);
        retained.node_bounds.extend(layer.node_bounds);
        retained.resize_boxes.extend(layer.resize_boxes);
        true
    }

    /// Whether the box's place follows from the viewport and its own style alone.
    fn stands_alone(&self, page: &Page) -> bool {
        let [_, height, style_width] = self.viewport;
        let Some(styles) = page.cached_style_for_viewport(style_width, height) else {
            return false;
        };
        let placed = styles.styles.get(&self.root.id()).is_some_and(|style| {
            style.position == Position::Absolute
                && style.display != Display::None
                && fixed_layers::has_inset_on_each_axis(style)
        });
        placed
            && std::iter::successors(Node::composed_parent(&self.root), Node::composed_parent)
                .filter(|ancestor| ancestor.element().is_some())
                .all(|ancestor| {
                    styles
                        .styles
                        .get(&ancestor.id())
                        .is_some_and(|style| passes_through(style))
                })
    }

    /// The box's nodes, unless some of them have geometry this pass would not rebuild.
    fn members(&self) -> Option<HashSet<NodeId>> {
        let mut members = HashSet::new();
        for node in Node::shadow_including_descendants(&self.root) {
            if node.shadow_root().is_some()
                || node.is_popover_open()
                || node.represents_content_navigable()
                || matches!(
                    node.tag_name(),
                    Some("html" | "body" | "input" | "select" | "textarea" | "video" | "audio")
                )
                || members.len() >= MAX_MEMBERS
            {
                return None;
            }
            members.insert(node.id());
        }
        Some(members)
    }
}

fn restyles_only(invalidation: &RenderInvalidation) -> bool {
    invalidation.impact.is_style_only()
        && !invalidation.impact.affects_intrinsic_size()
        && !invalidation.rebuild_style_rules
        && invalidation.removed_nodes.is_empty()
}

/// Whether a layout has nothing but boxes and text to hand over.
fn is_plain(layer: &LayoutOutput) -> bool {
    layer.sticky_offsets.is_empty()
        && layer.omitted_contents.is_empty()
        && layer.scroll_boxes.is_empty()
}

/// Whether an absolutely positioned box inside a box of this style is placed as if in its parent.
fn passes_through(style: &ComputedStyle) -> bool {
    style.display == Display::Block
        && style.position == Position::Static
        && style.zoom == 1.0
        && !style.has_transform()
        && !style.establishes_fixed_position_containing_block()
}

#[cfg(test)]
mod tests;
