//! The least width a row item can shrink to.

use super::super::*;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    /// Gives each row item its minimum main size.
    ///
    /// Measuring contents is not free, so it is skipped where the minimum cannot matter: an item
    /// that starts at its own width or its contents' width only gets smaller when the line is full.
    pub(super) fn set_row_minimums(
        &mut self,
        items: &mut [FlexItem],
        width: f32,
        container: &ComputedStyle,
    ) {
        for item in items.iter_mut() {
            let sized_by_basis = item
                .node
                .as_ref()
                .is_some_and(|node| self.styles.get(node).flex_basis != Length::Auto);
            if sized_by_basis {
                item.minimum = self.row_item_minimum(item, width);
            }
        }
        let gap = container
            .grid_column_gap
            .resolve(width, container.font_size)
            .unwrap_or(0.0)
            .max(0.0);
        let line = items.iter().map(FlexItem::hypothetical).sum::<f32>()
            + gap * items.len().saturating_sub(1) as f32;
        for item in items.iter_mut() {
            // Items that wrap only shrink when they are alone on a line.
            let used = if container.flex_wrap {
                item.basis
            } else {
                line
            };
            if used > width && item.shrink > 0.0 && item.minimum == 0.0 {
                item.minimum = self.row_item_minimum(item, width);
            }
        }
    }

    /// The minimum of an item's margin box: its `min-width`, or for `auto` the width of its
    /// contents, but no more than its own `width` and `max-width`. A scroll container can shrink
    /// to nothing.
    /// https://drafts.csswg.org/css-flexbox-1/#min-size-auto
    fn row_item_minimum(&mut self, item: &FlexItem, width: f32) -> f32 {
        let Some(node) = &item.node else {
            return self
                .float_inline_widths(&item.anonymous_atoms, Some(width), 0.0)
                .0;
        };
        let style = self.styles.get(node);
        let margin = style.margin.resolve(width, style.font_size).horizontal();
        let insets = style.padding.resolve(width, style.font_size).horizontal()
            + table::resolved_table_borders(node, style, width).horizontal();
        let resolve = |length: &Length| {
            resolve_outer_size(
                length.clone(),
                width,
                style.font_size,
                insets,
                style.box_sizing,
            )
        };
        let specified = self.outer_minimum_width(node, style, width, insets);
        let minimum = specified.unwrap_or_else(|| {
            if style.overflow_axes().0.scrollable() {
                return insets;
            }
            let limit = [&style.width, &style.max_width]
                .into_iter()
                .filter_map(resolve)
                .fold(f32::INFINITY, f32::min);
            self.min_content_outer_width(node, style, insets).min(limit)
        });
        minimum.max(insets) + margin
    }
}
