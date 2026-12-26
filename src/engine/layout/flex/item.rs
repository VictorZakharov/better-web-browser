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
        let style = self.styles.get(node);
        let edges = ItemEdges::resolve(style, percentage_basis);
        let stretched_sizes =
            containing_height.and_then(|height| edges.stretched(style, container_style, height));
        if !matches!(
            node.tag_name(),
            Some("img" | "image" | "input" | "textarea" | "svg")
        ) {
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
        let ItemEdges {
            border, padding, ..
        } = edges;
        let heights = used_content_height
            .map(|content| (content + border.vertical() + padding.vertical(), content))
            .or(stretched_sizes);
        let style = edges.atomic_item_style(style, width, heights);
        let atoms = self.collect_atomic_item(
            node,
            &style,
            InlineContainingBlock {
                width,
                height: containing_height,
            },
        );
        let bottom = self.layout_inline_atoms(&atoms, x, y, width, &style, &mut None, false);
        BlockMetrics::flowing_to(bottom)
    }

    fn collect_atomic_item(
        &self,
        node: &NodeRef,
        style: &ComputedStyle,
        containing_block: InlineContainingBlock,
    ) -> Vec<InlineAtom> {
        let mut atoms = Vec::new();
        match node.tag_name() {
            Some("img" | "image") => self.collect_image(node, style, &mut atoms, containing_block),
            Some("input") if is_image_button(node) => {
                self.collect_image(node, style, &mut atoms, containing_block)
            }
            Some("input" | "textarea") => {
                self.collect_input(node, style, &mut atoms, containing_block)
            }
            Some("svg") => self.collect_svg(node, style, &mut atoms, containing_block),
            _ => {}
        }
        atoms
    }
}

struct ItemEdges {
    margin: ResolvedEdges,
    border: ResolvedEdges,
    padding: ResolvedEdges,
}

impl ItemEdges {
    fn resolve(style: &ComputedStyle, basis: f32) -> Self {
        Self {
            margin: style.margin.resolve(basis, style.font_size),
            border: style.border_width.resolve(basis, style.font_size),
            padding: style.padding.resolve(basis, style.font_size),
        }
    }

    /// The border-box and content heights of an item that fills a line of this cross size.
    ///
    /// Flexbox cross-axis alignment stretches heights only in row containers.
    /// Column widths are resolved by layout_flex_column; their available height
    /// remains a percentage basis, not an instruction to stretch every child.
    fn stretched(
        &self,
        style: &ComputedStyle,
        container_style: &ComputedStyle,
        cross_size: f32,
    ) -> Option<(f32, f32)> {
        let stretches = container_style.flex_direction.is_row()
            && style.align_self.unwrap_or(container_style.align_items) == AlignItems::Stretch
            && style.height == Length::Auto
            && style.margin.top != Length::Auto
            && style.margin.bottom != Length::Auto;
        stretches.then(|| {
            let border_box = (cross_size - self.margin.vertical()).max(0.0);
            (
                border_box,
                (border_box - self.border.vertical() - self.padding.vertical()).max(0.0),
            )
        })
    }

    /// The style of a replaced item or control, with its resolved flex size as its own.
    /// `heights` are its border-box and content heights, when the line decides them.
    fn atomic_item_style(
        &self,
        style: &ComputedStyle,
        width: f32,
        heights: Option<(f32, f32)>,
    ) -> ComputedStyle {
        let mut style = style.clone();
        let border_box_width = (width - self.margin.horizontal()).max(1.0);
        style.width = Length::Px(if style.box_sizing == BoxSizing::BorderBox {
            border_box_width
        } else {
            (border_box_width - self.border.horizontal() - self.padding.horizontal()).max(1.0)
        });
        if let Some((border_box, content)) = heights {
            style.height = Length::Px(if style.box_sizing == BoxSizing::BorderBox {
                border_box
            } else {
                content
            });
        }
        style
    }
}
