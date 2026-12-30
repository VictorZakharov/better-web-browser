mod children;
mod control;
mod decoration;
mod effects;
mod extent;
pub(crate) mod filter;
pub(super) mod floats;
mod foreign_object;
mod frame;
pub(super) mod margins;
mod minimum_width;
pub(super) mod paint_order;
mod placement;
mod positioned;
pub(super) use positioned::AbsoluteScope;
mod positioned_width;
mod replaced;
mod scope_height;
mod sizing;
mod static_position;

use super::*;

#[path = "overflow.rs"]
mod overflow;
use frame::{BlockSpace, PaintMark};
impl<M: TextMeasurer> LayoutEngine<'_, M> {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine::layout) fn layout_block_attempt(
        &mut self,
        node: &NodeRef,
        containing_x: f32,
        y: f32,
        containing_width: f32,
        containing_height: Option<f32>,
        used_inline_size: Option<UsedInlineSize>,
        used_content_height: Option<f32>,
    ) -> BlockMetrics {
        let style = self.styles.get(node).clone();
        if style.display == Display::None {
            return BlockMetrics::flowing_to(y);
        }
        let outer_floats = self
            .block_establishes_context(node)
            .then(|| std::mem::take(&mut self.floats));
        let own_context = outer_floats.is_some();
        let start = self.open_block_paint(node);
        let control = input_control_data(node);
        let space = BlockSpace {
            x: containing_x,
            y,
            width: containing_width,
            height: containing_height,
        };
        let mut frame = self.block_frame(node, &style, space, used_inline_size);
        let mut geometry = self.place_block(&frame);
        let heights = self.block_heights(&frame, used_content_height, geometry.gutter_bottom);
        let image_height = frame.image_height(geometry.content_width);
        let decoration =
            self.begin_block_decoration(node, &style, frame.borders, geometry.border_box(0.0));
        let overflow_clip = self.begin_overflow_clip(node, &style);
        // Negative positioned levels paint after this background and before in-flow descendants.
        let in_flow = PaintMark::of(&self.output);
        let outer_scope = self.enter_block_scope(&frame, &geometry, &heights);
        let content_bottom =
            self.layout_block_content(&frame, &geometry, &heights, control.as_ref(), image_height);
        let content_bottom = if own_context {
            content_bottom.max(self.floats.bottom())
        } else {
            content_bottom
        };
        let content_height =
            self.settle_content_height(&frame, &geometry, &heights, content_bottom, in_flow.items);
        let rect = self.align_block(&frame, &mut geometry, content_height, start.items);
        self.record_block_boxes(&frame, &geometry, rect, content_height);
        let padding_rect = frame.padding_box(
            &geometry,
            geometry.gutter_right,
            frame.padding.top + content_height + frame.padding.bottom,
        );
        self.settle_scope_height(node, &style, padding_rect.height);
        let content_box = geometry.content_box(content_height);
        let positioning = self
            .exit_absolute_scope(outer_scope)
            .or_own(&style, padding_rect);
        // A replaced element's children (an object's hidden fallback) generate no boxes.
        if frame.image.is_none() {
            self.layout_positioned_children(node, positioning, content_box, in_flow);
        }
        self.finish_scroll_container(node, &style, padding_rect, in_flow.items);
        self.finish_overflow_clip(node, &style, overflow_clip, padding_rect);
        if style.visibility {
            self.paint_scrollbars(node, &style);
        }
        self.finish_block_decoration(&style, rect, decoration);
        if let Some(image) = frame.image.take()
            && self.emit_paint
            && style.visibility
        {
            image.paint(node, &mut self.output, &style, content_box);
        }
        self.layout_foreign_objects(node, content_box);
        self.project_control(&frame, control, rect);
        self.finish_block_effects(
            node,
            &style,
            rect,
            (frame.borders, frame.padding),
            start.items,
        );
        self.wrap_block_paint(node, &style, start.items);
        self.finish_positioned_flow_scope(node.id(), &style, start);
        if let Some(outer) = outer_floats {
            self.floats = outer;
        }
        BlockMetrics {
            border_box: Some(rect),
            bottom: frame.bottom(rect),
        }
    }

    /// Starts recording the block's paint range, and names it in back-to-front hit order.
    fn open_block_paint(&mut self, node: &NodeRef) -> PaintMark {
        let start = PaintMark::of(&self.output);
        if self.emit_paint {
            self.positioned_flow_scopes.push(Vec::new());
            if !node.is_generated_pseudo() {
                self.output.node_paint_order.push(node_id(node));
            }
        }
        start
    }
}
