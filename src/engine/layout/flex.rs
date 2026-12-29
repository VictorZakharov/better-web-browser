mod alignment;
mod children;
mod column;
mod flexible_lengths;
mod flow;
mod intrinsic;
mod item;
mod minimum;

use super::*;
use children::AnonymousRun;
pub(super) use children::has_rendered_text;

#[derive(Clone, Copy, Default)]
pub(super) struct CrossConstraints {
    pub minimum: f32,
    pub maximum: Option<f32>,
}

impl CrossConstraints {
    fn clamp(self, size: f32) -> f32 {
        size.min(self.maximum.unwrap_or(f32::INFINITY))
            .max(self.minimum)
    }
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn layout_flex(
        &mut self,
        node: &NodeRef,
        x: f32,
        y: f32,
        width: f32,
        containing_height: Option<f32>,
        cross: CrossConstraints,
        style: &ComputedStyle,
    ) -> f32 {
        let containing_block = InlineContainingBlock {
            width,
            height: containing_height,
        };
        let mut items = Vec::new();
        let mut text = AnonymousRun::default();
        for child in self.box_children(node) {
            if self.collect_flex_text(&child, &mut text, containing_block) {
                continue;
            }
            if let Some(atoms) = text.take() {
                items.push(self.anonymous_flex_item(atoms, width));
            }
            if self.is_flex_item(&child) {
                items.push(self.element_flex_item(child, width, style));
            }
        }
        if let Some(atoms) = text.take() {
            items.push(self.anonymous_flex_item(atoms, width));
        }
        if items.is_empty() {
            return y;
        }

        match style.flex_direction {
            FlexDirection::Column | FlexDirection::ColumnReverse => {
                self.layout_flex_column(&items, x, y, width, containing_height, style)
            }
            FlexDirection::Row | FlexDirection::RowReverse => {
                self.set_row_minimums(&mut items, width, style);
                self.layout_flex_rows(&items, x, y, width, containing_height, cross, style)
            }
        }
    }

    fn element_flex_item(
        &mut self,
        node: NodeRef,
        width: f32,
        container_style: &ComputedStyle,
    ) -> FlexItem {
        let style = self.styles.get(&node);
        let basis = if container_style.flex_direction.is_row() {
            self.flex_item_basis(&node, style, width)
        } else {
            // In a column, flex-basis is a height, not a width.
            let mut cross_style = style.clone();
            cross_style.flex_basis = Length::Auto;
            self.flex_item_basis(&node, &cross_style, width)
        };
        FlexItem {
            basis,
            minimum: 0.0,
            grow: style.flex_grow,
            shrink: style.flex_shrink,
            margin_start_auto: style.margin.left == Length::Auto,
            margin_end_auto: style.margin.right == Length::Auto,
            node: Some(node),
            anonymous_atoms: Vec::new(),
        }
    }

    pub(super) fn flex_item_basis(
        &mut self,
        node: &NodeRef,
        style: &ComputedStyle,
        available_width: f32,
    ) -> f32 {
        let margin = style.margin.resolve(available_width, style.font_size);
        let border = table::resolved_table_borders(node, style, available_width);
        let padding = style.padding.resolve(available_width, style.font_size);
        let insets = border.horizontal() + padding.horizontal();
        let specified = if style.flex_basis != Length::Auto {
            resolve_outer_size(
                style.flex_basis.clone(),
                available_width,
                style.font_size,
                insets,
                style.box_sizing,
            )
        } else {
            resolve_outer_size(
                style.width.clone(),
                available_width,
                style.font_size,
                insets,
                style.box_sizing,
            )
        };
        let specified = specified.or_else(|| {
            let vertical_insets = border.vertical() + padding.vertical();
            aspect_ratio::automatic_outer_width(
                style,
                None,
                &self.viewport,
                insets,
                vertical_insets,
            )
        });
        let intrinsic_width = if specified.is_some() {
            0.0
        } else if matches!(style.display, Display::Flex | Display::InlineFlex) {
            self.flex_container_intrinsic_width(node, style, Some(available_width))
        } else {
            self.block_container_intrinsic_width(node, Some(available_width))
        };
        let mut basis =
            specified.unwrap_or(intrinsic_width + insets).max(0.0) + margin.horizontal();
        if let Some(minimum) = resolve_outer_size(
            style.min_width.clone(),
            available_width,
            style.font_size,
            insets,
            style.box_sizing,
        ) {
            basis = basis.max(minimum + margin.horizontal());
        }
        if let Some(maximum) = resolve_outer_size(
            style.max_width.clone(),
            available_width,
            style.font_size,
            insets,
            style.box_sizing,
        ) {
            basis = basis.min(maximum + margin.horizontal());
        }
        basis
    }
}
