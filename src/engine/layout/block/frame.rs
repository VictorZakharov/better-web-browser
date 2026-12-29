//! A block's used width, edges and position, resolved before its contents are laid out.

use super::super::*;
use super::margins::MarginProfile;
use super::replaced::BlockImage;
use super::sizing::resolve_used_border_box_width;

/// What a containing block offers a block: a position, a width and, when definite, a height.
#[derive(Clone, Copy)]
pub(super) struct BlockSpace {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) width: f32,
    pub(super) height: Option<f32>,
}

/// Where a box starts in the paint lists.
#[derive(Clone, Copy)]
pub(in crate::engine::layout) struct PaintMark {
    pub(super) items: usize,
    pub(super) nodes: usize,
}

impl PaintMark {
    pub(super) fn of(output: &LayoutOutput) -> Self {
        Self {
            items: output.items.len(),
            nodes: output.node_paint_order.len(),
        }
    }
}

/// One block being laid out: what it was offered and what its style resolves to there.
pub(super) struct BlockFrame<'a> {
    pub(super) node: &'a NodeRef,
    pub(super) style: &'a ComputedStyle,
    pub(super) space: BlockSpace,
    pub(super) used_inline_size: Option<UsedInlineSize>,
    pub(super) percentage_basis: f32,
    pub(super) percentage_height_basis: Option<f32>,
    pub(super) margin_profile: MarginProfile,
    pub(super) margins: ResolvedEdges,
    pub(super) borders: ResolvedEdges,
    pub(super) padding: ResolvedEdges,
    pub(super) image: Option<BlockImage>,
    pub(super) authored_button: bool,
}

/// The block's used horizontal geometry, and its vertical position so far.
pub(super) struct BlockGeometry {
    pub(super) x: f32,
    pub(super) border_y: f32,
    pub(super) border_box_width: f32,
    pub(super) content_x: f32,
    pub(super) content_y: f32,
    pub(super) content_width: f32,
    pub(super) gutter_right: f32,
    pub(super) gutter_bottom: f32,
}

impl BlockGeometry {
    pub(super) fn border_box(&self, height: f32) -> RectF {
        RectF {
            x: self.x,
            y: self.border_y,
            width: self.border_box_width,
            height,
        }
    }

    pub(super) fn content_box(&self, height: f32) -> RectF {
        RectF {
            x: self.content_x,
            y: self.content_y,
            width: self.content_width,
            height,
        }
    }
}

impl BlockFrame<'_> {
    pub(super) fn horizontal_insets(&self) -> f32 {
        self.padding.horizontal() + self.borders.horizontal()
    }

    pub(super) fn vertical_insets(&self) -> f32 {
        self.padding.vertical() + self.borders.vertical()
    }

    pub(super) fn is_out_of_flow(&self) -> bool {
        matches!(self.style.position, Position::Absolute | Position::Fixed)
    }

    pub(super) fn image_height(&self, content_width: f32) -> Option<f32> {
        self.image.as_ref().map(|image| {
            image.content_height(
                self.node,
                self.style,
                content_width,
                self.percentage_height_basis,
                self.horizontal_insets(),
                self.vertical_insets(),
            )
        })
    }

    pub(super) fn padding_box(
        &self,
        geometry: &BlockGeometry,
        gutter_right: f32,
        height: f32,
    ) -> RectF {
        RectF {
            x: geometry.x + self.borders.left,
            y: geometry.border_y + self.borders.top,
            width: (geometry.border_box_width - self.borders.horizontal() - gutter_right).max(0.0),
            height,
        }
    }

    /// Where the flow continues below the block whose border box is `rect`.
    pub(super) fn bottom(&self, rect: RectF) -> f32 {
        if self.is_out_of_flow() {
            self.space.y
        } else if self.margin_profile.through {
            let MarginProfile { top, bottom, .. } = self.margin_profile;
            self.space.y + top.merge(bottom).size()
        } else {
            rect.y + rect.height + self.margins.bottom
        }
    }
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(super) fn block_frame<'a>(
        &mut self,
        node: &'a NodeRef,
        style: &'a ComputedStyle,
        space: BlockSpace,
        used_inline_size: Option<UsedInlineSize>,
    ) -> BlockFrame<'a> {
        let image = self.block_image(node);
        let percentage_basis = used_inline_size
            .map(|size| size.percentage_basis)
            .unwrap_or(space.width);
        let margin_profile = self.block_margin_profile(node, percentage_basis);
        let mut margins = style.margin.resolve(percentage_basis, style.font_size);
        margins.top = margin_profile.top.size();
        margins.bottom = margin_profile.bottom.size();
        BlockFrame {
            node,
            style,
            space,
            used_inline_size,
            percentage_basis,
            percentage_height_basis: if style.position == Position::Fixed {
                Some(self.viewport.height())
            } else {
                space.height
            },
            margin_profile,
            margins,
            borders: table::resolved_table_borders(node, style, percentage_basis),
            padding: style.padding.resolve(percentage_basis, style.font_size),
            image,
            authored_button: node.tag_name() == Some("button"),
        }
    }

    /// Resolves the block's width, then its position, which can depend on that width.
    pub(super) fn place_block(&mut self, frame: &BlockFrame<'_>) -> BlockGeometry {
        let BlockFrame {
            borders, padding, ..
        } = frame;
        let border_box_width = self.block_outer_width(frame);
        let (x, border_y) = self.resolve_block_position(frame, border_box_width);
        let (gutter_right, gutter_bottom) = self.scroll_gutter_sizes(frame.node, frame.style);
        BlockGeometry {
            x,
            border_y,
            border_box_width,
            content_x: x + borders.left + padding.left,
            content_y: border_y + borders.top + padding.top,
            content_width: (border_box_width
                - borders.horizontal()
                - padding.horizontal()
                - gutter_right)
                .max(0.0),
            gutter_right,
            gutter_bottom,
        }
    }

    fn block_outer_width(&mut self, frame: &BlockFrame<'_>) -> f32 {
        let caption_width =
            table::caption_outer_width(frame.node, frame.percentage_basis, self.styles);
        let width = resolve_used_border_box_width(
            frame.style,
            frame.space.width,
            frame.horizontal_insets(),
            frame.margins,
            self.automatic_block_width(frame, caption_width),
            frame.used_inline_size,
        );
        let width = if frame.used_inline_size.is_none() {
            self.content_minimum_width(frame.node, frame.style, frame.horizontal_insets())
                .map_or(width, |minimum| width.max(minimum))
        } else {
            width
        };
        let width = if frame.style.display.is_table() {
            self.table_used_width(
                frame.node,
                width,
                frame.horizontal_insets(),
                caption_width,
                frame.used_inline_size.is_some(),
            )
        } else {
            width
        };
        width.max(0.0)
    }

    fn automatic_block_width(&mut self, frame: &BlockFrame<'_>, caption_width: f32) -> f32 {
        let available_width = (frame.space.width - frame.margins.horizontal()).max(0.0);
        let ratio_width = aspect_ratio::automatic_outer_width(
            frame.style,
            frame.percentage_height_basis,
            &self.viewport,
            frame.horizontal_insets(),
            frame.vertical_insets(),
        )
        .filter(|_| frame.image.is_none());
        if let Some(width) = ratio_width {
            return width;
        }
        if frame.style.width == Length::Auto
            && let Some(width) = self.shrink_to_fit_width(frame, available_width)
        {
            return width;
        }
        if caption_width > 0.0 {
            return caption_width;
        }
        frame.image.as_ref().map_or(available_width, |image| {
            image.outer_width(
                frame.node,
                frame.style,
                frame.percentage_basis,
                frame.percentage_height_basis,
                frame.horizontal_insets(),
                frame.vertical_insets(),
            )
        })
    }

    /// The `auto` width of boxes that wrap their contents instead of filling their container.
    fn shrink_to_fit_width(&mut self, frame: &BlockFrame<'_>, available_width: f32) -> Option<f32> {
        let BlockFrame { node, style, .. } = *frame;
        if node.tag_name() == Some("select") {
            Some(select_data(node).preferred_width(style.font_size) + frame.horizontal_insets())
        } else if frame.authored_button || node.is_popover_open() {
            Some(self.fit_content_width(node, frame.percentage_basis, available_width))
        } else if frame.image.is_none() && frame.is_out_of_flow() {
            Some(self.positioned_auto_width(
                node,
                style,
                frame.space.width,
                frame.horizontal_insets(),
                frame.margins,
            ))
        } else {
            None
        }
    }

    /// The space that a scroll container's own scrollbars take at its right and bottom.
    fn scroll_gutter_sizes(&self, node: &NodeRef, style: &ComputedStyle) -> (f32, f32) {
        let (bar_x, bar_y) = self
            .scroll_gutters
            .get(&node.id())
            .copied()
            .unwrap_or_default();
        let size = |shown: bool| {
            if shown {
                style
                    .scrollbar_width
                    .thickness(self.page.scrollbar_thickness())
                    * style.effective_zoom
            } else {
                0.0
            }
        };
        (size(bar_y), size(bar_x))
    }
}
