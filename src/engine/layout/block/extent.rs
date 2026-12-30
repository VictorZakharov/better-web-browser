//! A block's height: its constraints, its contents, and what it moves once it is known.

use super::super::*;
use super::frame::{BlockFrame, BlockGeometry};
use super::{AbsoluteScope, positioned, sizing};

/// Content-box height limits, without the space of a horizontal scrollbar.
pub(super) struct BlockHeights {
    specified: Option<f32>,
    minimum: f32,
    maximum: Option<f32>,
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(super) fn block_heights(
        &self,
        frame: &BlockFrame<'_>,
        used_content_height: Option<f32>,
        gutter_bottom: f32,
    ) -> BlockHeights {
        let (specified, minimum, maximum) = sizing::resolve_height_constraints(
            frame.style,
            used_content_height,
            frame.percentage_height_basis,
            &self.viewport,
            frame.vertical_insets(),
            frame.margins,
            frame.node.is_popover_open(),
        );
        BlockHeights {
            specified: specified.map(|height| (height - gutter_bottom).max(0.0)),
            minimum: (minimum - gutter_bottom).max(0.0),
            maximum: maximum.map(|height| (height - gutter_bottom).max(0.0)),
        }
    }

    /// Until the block's height is known, nested absolute boxes see a guess (`scope_height`).
    pub(super) fn enter_block_scope(
        &mut self,
        frame: &BlockFrame<'_>,
        geometry: &BlockGeometry,
        heights: &BlockHeights,
    ) -> AbsoluteScope {
        let known = self
            .scope_heights
            .get(&frame.node.id())
            .copied()
            .or_else(|| {
                let height = heights.specified?;
                Some(height + frame.padding.top + frame.padding.bottom)
            });
        let guess = known.or(frame.space.height);
        let height = guess.unwrap_or_else(|| self.viewport.unread().height);
        self.enter_absolute_scope(
            frame.style,
            frame.padding_box(geometry, 0.0, height),
            ViewportReads {
                width: false,
                height: guess.is_none(),
            },
        )
    }

    /// Lays out the block's in-flow contents and returns their bottom edge.
    pub(super) fn layout_block_content(
        &mut self,
        frame: &BlockFrame<'_>,
        geometry: &BlockGeometry,
        heights: &BlockHeights,
        control: Option<&(ControlKind, String)>,
        image_height: Option<f32>,
    ) -> f32 {
        let BlockFrame { node, style, .. } = *frame;
        let (x, y, width) = (
            geometry.content_x,
            geometry.content_y,
            geometry.content_width,
        );
        if style.content_visibility_hidden {
            return y;
        }
        if let Some((kind, _)) = control.filter(|_| !frame.authored_button) {
            return y + default_control_content_height(node, kind, style);
        }
        if let Some(height) = image_height {
            return y + height;
        }
        match style.display {
            Display::Flex | Display::InlineFlex => self.layout_flex(
                node,
                x,
                y,
                width,
                heights.specified,
                flex::CrossConstraints {
                    minimum: heights.minimum,
                    maximum: heights.maximum,
                },
                style,
            ),
            Display::Grid => self.layout_grid(node, x, y, width, heights.specified, style),
            Display::Table | Display::InlineTable => {
                self.layout_table(node, x, y, width, heights.specified, style)
            }
            _ => self.layout_block_children(
                node,
                x,
                y,
                width,
                heights.specified,
                style,
                frame.margin_profile,
            ),
        }
    }

    /// The used content height for contents that end at `content_bottom`. In-flow paint, which
    /// starts at `in_flow_start`, moves here when the contents are aligned in a taller box.
    pub(super) fn settle_content_height(
        &mut self,
        frame: &BlockFrame<'_>,
        geometry: &BlockGeometry,
        heights: &BlockHeights,
        content_bottom: f32,
        in_flow_start: usize,
    ) -> f32 {
        let style = frame.style;
        let natural = if frame.margin_profile.through {
            0.0
        } else {
            (content_bottom - geometry.content_y).max(0.0)
        };
        let mut height = used_content_height(frame, geometry.content_width, heights, natural);
        if let Some(maximum) = heights.maximum {
            height = height.min(maximum);
        }
        height = height.max(heights.minimum);
        height = table::cell_content_height(style, height, natural);
        let offset = table::content_offset(style, height - natural);
        if offset != 0.0 {
            // Move in-flow content before resolving positioned children against
            // the unshifted containing block.
            self.translate_layout_subtree(
                Some(frame.node),
                in_flow_start,
                self.output.items.len(),
                0.0,
                offset,
            );
        }
        height
    }

    /// Moves the block, whose paint starts at `item_start`, to the bottom or center of its
    /// containing block when its insets ask for that. Returns its border box.
    pub(super) fn align_block(
        &mut self,
        frame: &BlockFrame<'_>,
        geometry: &mut BlockGeometry,
        content_height: f32,
        item_start: usize,
    ) -> RectF {
        let BlockFrame {
            node,
            style,
            borders,
            padding,
            ..
        } = *frame;
        let border_box_height = borders.top
            + padding.top
            + content_height
            + padding.bottom
            + borders.bottom
            + geometry.gutter_bottom;
        // Only a positioned box is aligned to the viewport's bottom or center.
        let viewport_height = |reads| match reads {
            true => self.viewport.height(),
            false => self.viewport.unread().height,
        };
        let shift = positioned::bottom_alignment_shift(
            style,
            frame
                .percentage_height_basis
                .unwrap_or_else(|| viewport_height(frame.is_out_of_flow())),
            border_box_height,
            frame.margins.bottom,
        ) + positioned::popover_center_shift(
            node,
            style,
            viewport_height(style.position == Position::Fixed),
            border_box_height,
        );
        if shift != 0.0 {
            self.translate_layout_subtree(
                Some(node),
                item_start,
                self.output.items.len(),
                0.0,
                shift,
            );
            geometry.border_y += shift;
            geometry.content_y += shift;
        }
        geometry.border_box(border_box_height)
    }

    pub(super) fn record_block_boxes(
        &mut self,
        frame: &BlockFrame<'_>,
        geometry: &BlockGeometry,
        border_box: RectF,
        content_height: f32,
    ) {
        if frame.node.is_generated_pseudo() {
            return;
        }
        let id = node_id(frame.node);
        self.output.node_bounds.insert(id, border_box);
        let mut resize = ResizeBox::from_content(
            geometry.content_width,
            content_height,
            frame.padding,
            frame.borders,
        );
        resize.border_width += geometry.gutter_right;
        resize.border_height += geometry.gutter_bottom;
        self.output.resize_boxes.insert(id, resize);
    }
}

fn used_content_height(
    frame: &BlockFrame<'_>,
    content_width: f32,
    heights: &BlockHeights,
    natural: f32,
) -> f32 {
    if frame.style.display.is_table() {
        return natural;
    }
    heights.specified.unwrap_or_else(|| {
        if frame.image.is_none() {
            aspect_ratio::automatic_block_height(
                frame.style,
                content_width,
                frame.horizontal_insets(),
                frame.vertical_insets(),
                natural,
            )
        } else {
            natural
        }
    })
}
