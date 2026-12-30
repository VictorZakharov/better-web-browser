//! Block position resolution for normal, floating, relative, absolute, and fixed boxes.

use super::super::*;
use super::frame::PaintMark;
use super::scope_height::depends_on_containing_height;
use super::static_position;
#[cfg(test)]
#[path = "positioned_tests.rs"]
mod tests;

impl ContainingBlock {
    /// The one `style`'s absolutely positioned children use: its padding box, once it is laid
    /// out, or this one from around it. Static boxes without a transform establish none.
    pub(super) fn or_own(self, style: &ComputedStyle, padding_box: RectF) -> Self {
        if establishes_containing_block(style) {
            Self {
                rect: padding_box,
                viewport: ViewportReads::default(),
                ..self
            }
        } else {
            self
        }
    }
}

pub(super) fn establishes_containing_block(style: &ComputedStyle) -> bool {
    style.position != Position::Static || style.has_transform()
}

/// The containing block of absolutely positioned descendants: the padding box of the nearest
/// ancestor that establishes one, or the initial containing block when `block` is `None`.
/// `depth` counts those ancestors, which tells a retained subtree whether the containing block
/// of a box inside it was established inside it (`note_containing_block`).
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::engine::layout) struct AbsoluteScope {
    block: Option<RectF>,
    /// What of the viewport `block` was taken from.
    viewport: ViewportReads,
    depth: usize,
    /// A box in this scope was placed by the height of `block`, which may still be a guess.
    height_used: bool,
}

/// A box that absolutely positioned descendants resolve against.
#[derive(Clone, Copy, Debug)]
pub(in crate::engine::layout) struct ContainingBlock {
    pub(super) rect: RectF,
    viewport: ViewportReads,
    depth: usize,
}

impl AbsoluteScope {
    pub(in crate::engine::layout) fn depth(self) -> usize {
        self.depth
    }

    /// The height that boxes in this scope were placed by, if any was.
    pub(super) fn used_height(self) -> Option<f32> {
        self.block
            .filter(|_| self.height_used)
            .map(|block| block.height)
    }
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    /// CSS 2.1 §10.1: absolute descendants of static boxes use the nearest positioned
    /// ancestor's padding box, or the initial containing block. Descendants are laid out
    /// before an auto-height ancestor's height is known, so the caller supplies the best
    /// available padding box (specified height, else the ancestor's own containing height).
    pub(super) fn enter_absolute_scope(
        &mut self,
        style: &ComputedStyle,
        padding_box: RectF,
        viewport: ViewportReads,
    ) -> AbsoluteScope {
        let previous = self.absolute_scope;
        if establishes_containing_block(style) {
            self.absolute_scope = AbsoluteScope {
                block: Some(padding_box),
                viewport,
                depth: previous.depth + 1,
                height_used: false,
            };
        }
        previous
    }

    /// Restores the enclosing scope. Returns its containing block, and the depth of the one this
    /// box's absolutely positioned children resolve against: the innermost scope, whether this
    /// box established it or not.
    pub(super) fn exit_absolute_scope(&mut self, previous: AbsoluteScope) -> ContainingBlock {
        let depth = self.absolute_scope.depth;
        // A box that established no scope leaves the one around it, with what was noted there.
        if depth > previous.depth {
            self.absolute_scope = previous;
        }
        let (rect, viewport) = match previous.block {
            Some(rect) => (rect, previous.viewport),
            None => (self.viewport.unread(), ViewportReads::BOTH),
        };
        ContainingBlock {
            rect,
            viewport,
            depth,
        }
    }

    pub(super) fn finish_positioned_flow_scope(
        &mut self,
        node: NodeId,
        style: &ComputedStyle,
        start: PaintMark,
    ) {
        if !self.emit_paint {
            return;
        }
        self.positioned_flow_scopes.pop();
        if !matches!(style.position, Position::Absolute | Position::Fixed)
            && let Some(parent) = self.positioned_flow_scopes.last_mut()
        {
            parent.push(engine::InFlowPaintStart {
                node,
                items: start.items,
                nodes: start.nodes,
            });
        }
    }

    /// Lays out `node`'s absolutely positioned children against `positioning`.
    pub(in crate::engine::layout) fn layout_positioned_children(
        &mut self,
        node: &NodeRef,
        positioning: ContainingBlock,
        content_box: RectF,
        in_flow: PaintMark,
    ) {
        let children = self.positioned_candidates(node);
        let mut groups = Vec::new();
        let container_style = self.styles.get(node);
        for (source_order, child) in children.iter().enumerate() {
            let child_style = self.styles.get(child);
            if !matches!(child_style.position, Position::Absolute | Position::Fixed)
                || child_style.display == Display::None
            {
                continue;
            }
            let start = PaintMark::of(&self.output);
            self.layout_positioned_child(child, container_style, positioning, content_box);
            if self.emit_paint {
                groups.push(PositionedPaintGroup {
                    source_order,
                    items: self.output.items.split_off(start.items),
                    nodes: self.output.node_paint_order.split_off(start.nodes),
                });
            }
        }
        if !groups.is_empty() {
            self.insert_positioned_groups(&children, groups, in_flow);
        }
    }

    fn layout_positioned_child(
        &mut self,
        child: &NodeRef,
        container_style: &ComputedStyle,
        positioning: ContainingBlock,
        content_box: RectF,
    ) {
        let style = self.styles.get(child);
        let item_start = self.output.items.len();
        // CSS 2.1 section 10.1: a positioned block establishes its padding box as the
        // containing block for absolutely positioned descendants. Fixed boxes still
        // select the initial containing block in resolve_block_position.
        let containing_block = if style.position == Position::Fixed {
            self.viewport.rect()
        } else {
            self.note_containing_block(positioning.depth);
            self.viewport.note(positioning.viewport);
            // Inside a static box, the scope is an ancestor's whose height is not settled yet.
            self.absolute_scope.height_used |= !establishes_containing_block(container_style)
                && depends_on_containing_height(style);
            positioning.rect
        };
        let metrics = self.layout_block(
            child,
            containing_block.x,
            containing_block.y,
            containing_block.width,
            Some(containing_block.height),
            None,
        );
        let margins = style
            .margin
            .resolve(containing_block.width, style.font_size);
        let border_box = metrics
            .border_box
            .or_else(|| self.output.node_bounds.get(&child.id()).copied())
            .unwrap_or_default();
        let aligned = static_position::aligned_offset(
            container_style,
            style,
            content_box,
            (
                border_box.width + margins.horizontal(),
                border_box.height + margins.vertical(),
            ),
        );
        let (dx, dy) = static_shift(style, content_box, containing_block, aligned);
        if dx != 0.0 || dy != 0.0 {
            let item_end = self.output.items.len();
            self.translate_layout_subtree(Some(child), item_start, item_end, dx, dy);
        }
    }

    /// Puts each absolutely positioned child's paint at its place in tree order: before the next
    /// in-flow sibling. Stack levels are sorted once, in `paint_order::finalize`, where a child
    /// can be compared with the descendants that escape its siblings. That sort is stable, so
    /// tree order has to be intact for equal levels.
    /// https://www.w3.org/TR/CSS22/zindex.html#painting-order
    fn insert_positioned_groups(
        &mut self,
        children: &[NodeRef],
        groups: Vec<PositionedPaintGroup>,
        in_flow: PaintMark,
    ) {
        let end = PaintMark::of(&self.output);
        let mut places = self.following_paint_starts(children, end);
        let mut tail = PaintMark::of(&self.output);
        for group in &groups {
            let place = &mut places[group.source_order];
            // Line clamping can remove paint that a recorded start still names.
            place.items = place.items.clamp(in_flow.items, end.items);
            place.nodes = place.nodes.clamp(in_flow.nodes, end.nodes);
            tail.items = tail.items.min(place.items);
            tail.nodes = tail.nodes.min(place.nodes);
        }
        let mut groups = groups
            .into_iter()
            .map(|group| (places[group.source_order], group))
            .collect::<Vec<_>>();
        // `order` can put a later flex item's paint first; equal places keep source order.
        groups.sort_by_key(|(place, _)| place.items);
        let items = self.output.items.split_off(tail.items);
        let nodes = self.output.node_paint_order.split_off(tail.nodes);
        let (mut items, mut nodes) = (items.into_iter(), nodes.into_iter());
        for (place, group) in groups {
            let before = place.items.saturating_sub(tail.items);
            self.output.items.extend(items.by_ref().take(before));
            self.output.items.extend(group.items);
            let before = place.nodes.saturating_sub(tail.nodes);
            self.output
                .node_paint_order
                .extend(nodes.by_ref().take(before));
            self.output.node_paint_order.extend(group.nodes);
            tail.items = tail.items.max(place.items);
            tail.nodes = tail.nodes.max(place.nodes);
        }
        self.output.items.extend(items);
        self.output.node_paint_order.extend(nodes);
    }

    /// For each child, where the paint of the next in-flow sibling starts, or `end`.
    fn following_paint_starts(&self, children: &[NodeRef], end: PaintMark) -> Vec<PaintMark> {
        let starts = self
            .positioned_flow_scopes
            .last()
            .into_iter()
            .flatten()
            .map(|start| (start.node, start))
            .collect::<crate::engine::dom::node::NodeMap<_, _>>();
        let mut following = end;
        let mut places = vec![end; children.len()];
        for (place, child) in places.iter_mut().zip(children).rev() {
            *place = following;
            if let Some(start) = starts.get(&child.id()) {
                following = PaintMark {
                    items: start.items,
                    nodes: start.nodes,
                };
            }
        }
        places
    }

    /// Box children plus the absolutely positioned boxes nested in static inline children
    /// that have an inset on both axes, in tree order. A non-positioned inline box establishes no containing block, so those
    /// descendants belong to this block's positioning scope (CSS 2.1 §10.1).
    fn positioned_candidates(&self, node: &NodeRef) -> Vec<NodeRef> {
        fn nested<M: TextMeasurer>(
            engine: &LayoutEngine<'_, M>,
            inline: &NodeRef,
            output: &mut Vec<NodeRef>,
        ) {
            let style = engine.styles.get(inline);
            if style.display != Display::Inline
                || style.position != Position::Static
                || style.has_transform()
                || inline.represents_content_navigable()
            {
                return;
            }
            for child in engine.box_children(inline) {
                let child_style = engine.styles.get(&child);
                if matches!(child_style.position, Position::Absolute | Position::Fixed) {
                    // The static position inside a line box is not recorded, so only boxes
                    // that never use it (an inset on each axis) are laid out from here.
                    let placed = |start: &Length, end: &Length| {
                        *start != Length::Auto || *end != Length::Auto
                    };
                    if placed(&child_style.left, &child_style.right)
                        && placed(&child_style.top, &child_style.bottom)
                    {
                        output.push(child);
                    }
                } else {
                    nested(engine, &child, output);
                }
            }
        }
        let mut candidates = Vec::new();
        for child in self.box_children(node) {
            candidates.push(child.clone());
            nested(self, &child, &mut candidates);
        }
        candidates
    }
}

/// How far a box laid out at its containing block's corner moves on the axes where both insets
/// are auto: the hypothetical in-flow position supplies those. Definite insets still resolve
/// from the actual containing block, which can differ for fixed boxes.
/// https://www.w3.org/TR/CSS22/visudet.html#abs-non-replaced-width
fn static_shift(
    style: &ComputedStyle,
    content_box: RectF,
    containing_block: RectF,
    aligned: (f32, f32),
) -> (f32, f32) {
    let dx = if style.left == Length::Auto && style.right == Length::Auto {
        content_box.x + aligned.0 - containing_block.x
    } else {
        0.0
    };
    let dy = if style.top == Length::Auto && style.bottom == Length::Auto {
        content_box.y + aligned.1 - containing_block.y
    } else {
        0.0
    };
    (dx, dy)
}

struct PositionedPaintGroup {
    source_order: usize,
    items: Vec<DisplayItem>,
    nodes: Vec<NodeId>,
}

pub(super) fn bottom_alignment_shift(
    style: &ComputedStyle,
    containing_height: f32,
    border_box_height: f32,
    margin_bottom: f32,
) -> f32 {
    // With an automatic top inset, bottom constrains the bottom margin edge. Resolve
    // the used height first (including auto/min/max sizing), then solve for the top.
    // https://www.w3.org/TR/CSS22/visudet.html#abs-non-replaced-height
    if matches!(style.position, Position::Absolute | Position::Fixed)
        && style.top == Length::Auto
        && style
            .bottom
            .resolve(containing_height, style.font_size)
            .is_some()
    {
        -border_box_height - margin_bottom
    } else {
        0.0
    }
}

pub(super) fn popover_center_shift(
    node: &NodeRef,
    style: &ComputedStyle,
    containing_height: f32,
    border_box_height: f32,
) -> f32 {
    if !node.is_popover_open()
        || style.position != Position::Fixed
        || style.margin.top != Length::Auto
        || style.margin.bottom != Length::Auto
    {
        return 0.0;
    }
    let (Some(top), Some(bottom)) = (
        style.top.resolve(containing_height, style.font_size),
        style.bottom.resolve(containing_height, style.font_size),
    ) else {
        return 0.0;
    };
    // CSS positioned layout splits positive free space between automatic margins.
    (containing_height - top - bottom - border_box_height).max(0.0) / 2.0
}
