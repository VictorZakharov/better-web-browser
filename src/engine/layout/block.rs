mod children;
mod control;
mod decoration;
mod effects;
pub(crate) mod filter;
pub(super) mod floats;
mod foreign_object;
pub(super) mod margins;
pub(super) mod paint_order;
mod positioned;
pub(super) use positioned::AbsoluteScope;
mod positioned_width;
mod replaced;
mod sizing;
mod static_position;

use super::*;

#[path = "overflow.rs"]
mod overflow;
use sizing::resolve_used_border_box_width;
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
        let own_context = self.block_establishes_context(node);
        let outer_floats = own_context.then(|| std::mem::take(&mut self.floats));
        let item_start = self.output.items.len();
        let node_start = self.output.node_paint_order.len();
        if self.emit_paint {
            self.positioned_flow_scopes.push(Vec::new());
        }
        if self.emit_paint && !node.is_generated_pseudo() {
            self.output.node_paint_order.push(node_id(node));
        }
        let block_control = input_control_data(node);
        let authored_button = node.tag_name() == Some("button");
        let block_image = self.block_image(node);

        let percentage_basis = used_inline_size
            .map(|size| size.percentage_basis)
            .unwrap_or(containing_width);
        let margin_profile = self.block_margin_profile(node, percentage_basis);
        let mut margins = style.margin.resolve(percentage_basis, style.font_size);
        margins.top = margin_profile.top.size();
        margins.bottom = margin_profile.bottom.size();
        let borders = table::resolved_table_borders(node, &style, percentage_basis);
        let padding = style.padding.resolve(percentage_basis, style.font_size);
        let horizontal_insets = padding.horizontal() + borders.horizontal();
        let vertical_insets = padding.vertical() + borders.vertical();
        let percentage_height_basis = if style.position == Position::Fixed {
            Some(self.viewport.height())
        } else {
            containing_height
        };
        let available_width = (containing_width - margins.horizontal()).max(0.0);
        let caption_width = table::caption_outer_width(node, percentage_basis, self.styles);
        let normal_automatic_width = block_image.as_ref().map_or(available_width, |image| {
            image.outer_width(
                node,
                &style,
                percentage_basis,
                percentage_height_basis,
                horizontal_insets,
                vertical_insets,
            )
        });
        let ratio_width = aspect_ratio::automatic_outer_width(
            &style,
            percentage_height_basis,
            &self.viewport,
            horizontal_insets,
            vertical_insets,
        )
        .filter(|_| block_image.is_none());
        let automatic_width = if let Some(width) = ratio_width {
            width
        } else if node.tag_name() == Some("select") && style.width == Length::Auto {
            select_data(node).preferred_width(style.font_size) + horizontal_insets
        } else if (authored_button || node.is_popover_open()) && style.width == Length::Auto {
            self.fit_content_width(node, percentage_basis, available_width)
        } else if block_image.is_none()
            && style.width == Length::Auto
            && matches!(style.position, Position::Absolute | Position::Fixed)
        {
            self.positioned_auto_width(node, &style, containing_width, horizontal_insets, margins)
        } else if caption_width > 0.0 {
            caption_width
        } else {
            normal_automatic_width
        };
        let mut border_box_width = resolve_used_border_box_width(
            &style,
            containing_width,
            horizontal_insets,
            margins,
            automatic_width,
            used_inline_size,
        );
        if style.display.is_table() {
            border_box_width = self.table_used_width(
                node,
                border_box_width,
                horizontal_insets,
                caption_width,
                used_inline_size.is_some(),
            );
        }
        border_box_width = border_box_width.max(0.0);

        let (x, mut border_y) = self.resolve_block_position(
            &style,
            containing_x,
            y,
            containing_width,
            containing_height,
            margins,
            border_box_width,
        );

        let content_x = x + borders.left + padding.left;
        let mut content_y = border_y + borders.top + padding.top;
        let (bar_x, bar_y) = self
            .scroll_gutters
            .get(&node.id())
            .copied()
            .unwrap_or_default();
        let gutter_right = if bar_y {
            style
                .scrollbar_width
                .thickness(self.page.scrollbar_thickness())
                * style.effective_zoom
        } else {
            0.0
        };
        let gutter_bottom = if bar_x {
            style
                .scrollbar_width
                .thickness(self.page.scrollbar_thickness())
                * style.effective_zoom
        } else {
            0.0
        };
        let content_width =
            (border_box_width - borders.horizontal() - padding.horizontal() - gutter_right)
                .max(0.0);
        let (specified_height, minimum_height, maximum_height) = sizing::resolve_height_constraints(
            &style,
            used_content_height,
            percentage_height_basis,
            &self.viewport,
            vertical_insets,
            margins,
            node.is_popover_open(),
        );
        let specified_height = specified_height.map(|height| (height - gutter_bottom).max(0.0));
        let minimum_height = (minimum_height - gutter_bottom).max(0.0);
        let maximum_height = maximum_height.map(|height| (height - gutter_bottom).max(0.0));
        let block_image_height = block_image.as_ref().map(|image| {
            image.content_height(
                node,
                &style,
                content_width,
                percentage_height_basis,
                horizontal_insets,
                vertical_insets,
            )
        });
        let decoration = self.begin_block_decoration(
            node,
            &style,
            borders,
            RectF {
                x,
                y: border_y,
                width: border_box_width,
                height: 0.0,
            },
        );
        let overflow_clip = self.begin_overflow_clip(node, &style);
        // Negative positioned levels paint after this background and before in-flow descendants.
        let in_flow_paint_start = self.output.items.len();
        let in_flow_node_start = self.output.node_paint_order.len();

        // Until this box's height is known, nested absolute boxes see its specified height.
        let padding_box = RectF {
            x: x + borders.left,
            y: border_y + borders.top,
            width: (border_box_width - borders.horizontal()).max(0.0),
            height: specified_height.map_or_else(
                || containing_height.unwrap_or(self.viewport.unread().height),
                |height| height + padding.top + padding.bottom,
            ),
        };
        let absolute_scope = self.enter_absolute_scope(
            &style,
            padding_box,
            ViewportReads {
                width: false,
                height: specified_height.is_none() && containing_height.is_none(),
            },
        );
        let content_bottom = if style.content_visibility_hidden {
            content_y
        } else if let Some((kind, _)) = block_control.as_ref().filter(|_| !authored_button) {
            content_y + default_control_content_height(node, kind, &style)
        } else if let Some(height) = block_image_height {
            content_y + height
        } else {
            match style.display {
                Display::Flex | Display::InlineFlex => self.layout_flex(
                    node,
                    content_x,
                    content_y,
                    content_width,
                    specified_height,
                    flex::CrossConstraints {
                        minimum: minimum_height,
                        maximum: maximum_height,
                    },
                    &style,
                ),
                Display::Grid => self.layout_grid(
                    node,
                    content_x,
                    content_y,
                    content_width,
                    specified_height,
                    &style,
                ),
                Display::Table | Display::InlineTable => self.layout_table(
                    node,
                    content_x,
                    content_y,
                    content_width,
                    specified_height,
                    &style,
                ),
                _ => self.layout_block_children(
                    node,
                    content_x,
                    content_y,
                    content_width,
                    specified_height,
                    &style,
                    margin_profile,
                ),
            }
        };
        let content_bottom = if own_context {
            content_bottom.max(self.floats.bottom())
        } else {
            content_bottom
        };
        let natural_content_height = if margin_profile.through {
            0.0
        } else {
            (content_bottom - content_y).max(0.0)
        };
        let used_content_height = if style.display.is_table() {
            natural_content_height
        } else {
            specified_height.unwrap_or_else(|| {
                if block_image.is_none() {
                    aspect_ratio::automatic_block_height(
                        &style,
                        content_width,
                        horizontal_insets,
                        vertical_insets,
                        natural_content_height,
                    )
                } else {
                    natural_content_height
                }
            })
        };
        let mut content_height = used_content_height;
        if let Some(maximum_height) = maximum_height {
            content_height = content_height.min(maximum_height);
        }
        content_height = content_height.max(minimum_height);
        content_height = table::cell_content_height(&style, content_height, natural_content_height);
        let offset = table::content_offset(&style, content_height - natural_content_height);
        if offset != 0.0 {
            // Move in-flow content before resolving positioned children against
            // the unshifted containing block.
            self.translate_layout_subtree(
                Some(node),
                in_flow_paint_start,
                self.output.items.len(),
                0.0,
                offset,
            );
        }
        let border_box_height = borders.top
            + padding.top
            + content_height
            + padding.bottom
            + borders.bottom
            + gutter_bottom;
        // Only a positioned box is aligned to the viewport's bottom or center.
        let viewport_height = |reads| match reads {
            true => self.viewport.height(),
            false => self.viewport.unread().height,
        };
        let positioned = matches!(style.position, Position::Absolute | Position::Fixed);
        let bottom_shift = positioned::bottom_alignment_shift(
            &style,
            percentage_height_basis.unwrap_or_else(|| viewport_height(positioned)),
            border_box_height,
            margins.bottom,
        ) + positioned::popover_center_shift(
            node,
            &style,
            viewport_height(style.position == Position::Fixed),
            border_box_height,
        );
        if bottom_shift != 0.0 {
            self.translate_layout_subtree(
                Some(node),
                item_start,
                self.output.items.len(),
                0.0,
                bottom_shift,
            );
            border_y += bottom_shift;
            content_y += bottom_shift;
        }
        let rect = RectF {
            x,
            y: border_y,
            width: border_box_width,
            height: border_box_height,
        };
        if !node.is_generated_pseudo() {
            self.output.node_bounds.insert(node_id(node), rect);
            let mut resize =
                ResizeBox::from_content(content_width, content_height, padding, borders);
            resize.border_width += gutter_right;
            resize.border_height += gutter_bottom;
            self.output.resize_boxes.insert(node_id(node), resize);
        }
        let padding_rect = RectF {
            x: x + borders.left,
            y: border_y + borders.top,
            width: (border_box_width - borders.horizontal() - gutter_right).max(0.0),
            height: padding.top + content_height + padding.bottom,
        };
        let positioning = self
            .exit_absolute_scope(absolute_scope)
            .or_own(&style, padding_rect);
        // A replaced element's children (an object's hidden fallback) generate no boxes.
        if block_image.is_none() {
            self.layout_positioned_children(
                node,
                positioning,
                RectF {
                    x: content_x,
                    y: content_y,
                    width: content_width,
                    height: content_height,
                },
                in_flow_paint_start,
                in_flow_node_start,
            );
        }
        self.finish_scroll_container(node, &style, padding_rect, in_flow_paint_start);
        self.finish_overflow_clip(node, &style, overflow_clip, padding_rect);
        if style.visibility {
            self.paint_scrollbars(node, &style);
        }
        self.finish_block_decoration(&style, rect, decoration);
        if self.emit_paint
            && style.visibility
            && let Some(image) = block_image
        {
            image.paint(
                node,
                &mut self.output,
                &style,
                RectF {
                    x: content_x,
                    y: content_y,
                    width: content_width,
                    height: content_height,
                },
            );
        }
        self.layout_foreign_objects(
            node,
            RectF {
                x: content_x,
                y: content_y,
                width: content_width,
                height: content_height,
            },
        );
        self.project_control(
            node,
            block_control,
            &style,
            rect,
            borders,
            padding,
            authored_button,
        );
        self.finish_block_effects(node, &style, rect, (borders, padding), item_start);
        self.wrap_block_paint(node, &style, item_start);
        self.finish_positioned_flow_scope(node.id(), &style, item_start, node_start);

        let flow_bottom = if margin_profile.through {
            y + margin_profile.top.merge(margin_profile.bottom).size()
        } else {
            border_y + border_box_height + margins.bottom
        };
        if let Some(outer) = outer_floats {
            self.floats = outer;
        }
        BlockMetrics {
            border_box: Some(rect),
            bottom: if matches!(style.position, Position::Absolute | Position::Fixed) {
                y
            } else {
                flow_bottom
            },
        }
    }
}
