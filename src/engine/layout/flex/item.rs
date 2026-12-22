//! Layout of one flex item's resolved main size.

use super::super::*;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn layout_flex_item(
        &mut self,
        item: &FlexItem,
        x: f32,
        y: f32,
        width: f32,
        percentage_basis: f32,
        containing_height: Option<f32>,
        container_style: &ComputedStyle,
        used_content_height: Option<f32>,
    ) -> BlockMetrics {
        let Some(node) = item.node.as_ref() else {
            // Anonymous flex runs are single inline flushes with an ephemeral
            // clamp budget derived from the container style.
            let bottom = self.layout_inline_atoms(
                &item.anonymous_atoms,
                x,
                y,
                width,
                container_style,
                &mut None,
                false,
            );
            return BlockMetrics::flowing_to(bottom);
        };
        let original_style = self.styles.get(node).clone();
        // Flexbox cross-axis alignment stretches heights only in row containers.
        // Column widths are resolved by layout_flex_column; their available height
        // remains a percentage basis, not an instruction to stretch every child.
        let stretched_sizes = containing_height
            .filter(|_| {
                container_style.flex_direction.is_row()
                    && original_style
                        .align_self
                        .unwrap_or(container_style.align_items)
                        == AlignItems::Stretch
                    && original_style.height == Length::Auto
                    && original_style.margin.top != Length::Auto
                    && original_style.margin.bottom != Length::Auto
            })
            .map(|cross_size| {
                let margins = original_style
                    .margin
                    .resolve(percentage_basis, original_style.font_size);
                let border = original_style
                    .border_width
                    .resolve(percentage_basis, original_style.font_size);
                let padding = original_style
                    .padding
                    .resolve(percentage_basis, original_style.font_size);
                let border_box = (cross_size - margins.vertical()).max(0.0);
                (
                    border_box,
                    (border_box - border.vertical() - padding.vertical()).max(0.0),
                )
            });
        let tag = node.tag_name().unwrap_or_default();
        if !matches!(tag, "img" | "image" | "input" | "textarea" | "svg") {
            return self.layout_block_with_content_height(
                node,
                x,
                y,
                width,
                containing_height,
                Some(UsedInlineSize {
                    outer: width,
                    percentage_basis,
                }),
                used_content_height.or_else(|| stretched_sizes.map(|(_, content)| content)),
            );
        }

        let mut style = original_style;
        let margin = style.margin.resolve(percentage_basis, style.font_size);
        let border = style
            .border_width
            .resolve(percentage_basis, style.font_size);
        let padding = style.padding.resolve(percentage_basis, style.font_size);
        let border_box_width = (width - margin.horizontal()).max(1.0);
        style.width = Length::Px(if style.box_sizing == BoxSizing::BorderBox {
            border_box_width
        } else {
            (border_box_width - border.horizontal() - padding.horizontal()).max(1.0)
        });
        if let Some((border_box, content)) = used_content_height
            .map(|content| (content + border.vertical() + padding.vertical(), content))
            .or(stretched_sizes)
        {
            style.height = Length::Px(if style.box_sizing == BoxSizing::BorderBox {
                border_box
            } else {
                content
            });
        }

        let mut atoms = Vec::new();
        match tag {
            "img" | "image" => self.collect_image(
                node,
                &style,
                None,
                &mut atoms,
                InlineContainingBlock {
                    width,
                    height: containing_height,
                },
            ),
            "input"
                if node
                    .attr("type")
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("image"))
                    && node.attr("src").is_some_and(|src| !src.trim().is_empty()) =>
            {
                self.collect_image(
                    node,
                    &style,
                    None,
                    &mut atoms,
                    InlineContainingBlock {
                        width,
                        height: containing_height,
                    },
                )
            }
            "input" | "textarea" => self.collect_input(
                node,
                &style,
                &mut atoms,
                InlineContainingBlock {
                    width,
                    height: containing_height,
                },
            ),
            "svg" => self.collect_svg(
                node,
                &style,
                &mut atoms,
                InlineContainingBlock {
                    width,
                    height: containing_height,
                },
            ),
            _ => {}
        }
        let bottom = self.layout_inline_atoms(&atoms, x, y, width, &style, &mut None, false);
        BlockMetrics::flowing_to(bottom)
    }
}
