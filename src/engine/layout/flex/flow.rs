//! Main-axis ordering, line construction, and flex-line placement.

use super::super::*;
use super::alignment::{MainSpacing, cross_offset};
use super::flexible_lengths::{self, FlexibleSize};

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn layout_flex_rows(
        &mut self,
        items: &[FlexItem],
        x: f32,
        y: f32,
        width: f32,
        containing_height: Option<f32>,
        cross: super::CrossConstraints,
        style: &ComputedStyle,
    ) -> f32 {
        let gap = style
            .grid_column_gap
            .resolve(width, style.font_size)
            .unwrap_or(0.0)
            .max(0.0);
        let row_gap = style
            .grid_row_gap
            .resolve(width, style.font_size)
            .unwrap_or(0.0)
            .max(0.0);
        let row = FlexRow {
            x,
            width,
            gap,
            containing_height,
            cross: if style.flex_wrap {
                super::CrossConstraints::default()
            } else {
                cross
            },
            style,
        };
        let lines = flex_lines(items, width, gap, style.flex_wrap);
        let line_count = lines.len();
        let mut cursor_y = y;
        for (index, line) in lines.into_iter().enumerate() {
            let line = &items[line];
            cursor_y = if style.flex_direction.is_reverse() {
                let reversed = line.iter().rev().cloned().collect::<Vec<_>>();
                self.layout_flex_row_line(&reversed, cursor_y, &row)
            } else {
                self.layout_flex_row_line(line, cursor_y, &row)
            };
            if index + 1 < line_count {
                cursor_y += row_gap;
            }
        }
        cursor_y
    }

    /// The most an item's margin box may grow to, never below its flex base size.
    fn flex_row_item_maximum(&self, item: &FlexItem, width: f32) -> f32 {
        let Some(node) = &item.node else {
            return f32::INFINITY;
        };
        let style = self.styles.get(node);
        let border = table::resolved_table_borders(node, style, width);
        let padding = style.padding.resolve(width, style.font_size);
        let margin = style.margin.resolve(width, style.font_size);
        resolve_outer_size(
            style.max_width.clone(),
            width,
            style.font_size,
            border.horizontal() + padding.horizontal(),
            style.box_sizing,
        )
        .map_or(f32::INFINITY, |maximum| {
            (maximum + margin.horizontal()).max(item.basis)
        })
    }

    fn layout_flex_row_line(&mut self, items: &[FlexItem], y: f32, row: &FlexRow<'_>) -> f32 {
        let (width, style) = (row.width, row.style);
        let gap_width = row.gap * items.len().saturating_sub(1) as f32;
        let sizes = self.flex_row_sizes(items, width, gap_width);
        let unused = (width - gap_width - sizes.iter().sum::<f32>()).max(0.0);
        let automatic_margin_count = items
            .iter()
            .map(|item| item.margin_start_auto as usize + item.margin_end_auto as usize)
            .sum::<usize>();
        let spacing = MainSpacing::new(style, unused, automatic_margin_count, items.len());

        let control_line = self.control_line_height(items, &sizes, y, row);

        let mut cursor_x = row.x + spacing.offset;
        let mut painted = Vec::with_capacity(items.len());
        let mut row_height = 0.0_f32;
        for (index, (item, item_width)) in items.iter().zip(sizes).enumerate() {
            if item.margin_start_auto {
                cursor_x += spacing.auto_margin;
            }
            let output_start = self.output.items.len();
            let metrics = self.layout_flex_item(
                item,
                cursor_x,
                y,
                item_width.max(1.0),
                width,
                row.containing_height
                    .or(control_line.filter(|_| self.is_automatic_control(item))),
                style,
                None,
            );
            let output_end = self.output.items.len();
            let item_height = (metrics.bottom - y).max(0.0);
            row_height = row_height.max(item_height);
            painted.push((output_start..output_end, item_height));
            cursor_x += item_width;
            if item.margin_end_auto {
                cursor_x += spacing.auto_margin;
            }
            if index + 1 < items.len() {
                cursor_x += row.gap + spacing.extra_gap;
            }
        }

        // Flexbox 9.4 clamps a single line's cross size before aligning its items.
        // A minimum is not a definite percentage-height basis for those items.
        let cross_size = row.cross.clamp(row.containing_height.unwrap_or(row_height));
        for (item, (paint, item_height)) in items.iter().zip(painted) {
            let offset_y = self.row_item_offset(item, style, cross_size - item_height);
            if offset_y != 0.0 {
                self.translate_layout_subtree(
                    item.node.as_ref(),
                    paint.start,
                    paint.end,
                    0.0,
                    offset_y,
                );
            }
        }
        y + cross_size
    }

    /// The cross size of an automatic-height line that has controls to stretch. Controls are
    /// atomic, so their height must be known before they are laid out.
    /// https://drafts.csswg.org/css-flexbox-1/#algo-stretch
    fn control_line_height(
        &mut self,
        items: &[FlexItem],
        sizes: &[f32],
        y: f32,
        row: &FlexRow<'_>,
    ) -> Option<f32> {
        if row.containing_height.is_some()
            || !items.iter().any(|item| self.is_automatic_control(item))
        {
            return None;
        }
        let output = std::mem::take(&mut self.output);
        let emit_paint = std::mem::replace(&mut self.emit_paint, false);
        let retain_fragments = std::mem::replace(&mut self.retain_fragments, false);
        let mut height = 0.0_f32;
        for (item, size) in items.iter().zip(sizes) {
            let size = size.max(1.0);
            let metrics =
                self.layout_flex_item(item, row.x, y, size, row.width, None, row.style, None);
            height = height.max(metrics.bottom - y);
        }
        self.output = output;
        self.emit_paint = emit_paint;
        self.retain_fragments = retain_fragments;
        Some(row.cross.clamp(height))
    }

    fn is_automatic_control(&self, item: &FlexItem) -> bool {
        item.node.as_ref().is_some_and(|node| {
            matches!(node.tag_name(), Some("input" | "textarea"))
                && self.styles.get(node).height == Length::Auto
        })
    }

    /// How far an item moves down in a line with `free` space below it.
    fn row_item_offset(&self, item: &FlexItem, container: &ComputedStyle, free: f32) -> f32 {
        let Some(style) = item.node.as_ref().map(|node| self.styles.get(node)) else {
            return cross_offset(false, false, container.align_items, free);
        };
        cross_offset(
            style.margin.top == Length::Auto,
            style.margin.bottom == Length::Auto,
            style.align_self.unwrap_or(container.align_items),
            free,
        )
    }

    /// The items' outer widths once they have grown or shrunk to fill the line.
    fn flex_row_sizes(&self, items: &[FlexItem], width: f32, gap_width: f32) -> Vec<f32> {
        let mut sizes = items.iter().map(|item| item.basis).collect::<Vec<_>>();
        let basis_sum = sizes.iter().sum::<f32>();
        let free = width - gap_width - basis_sum;
        if free > 0.0 && items.iter().any(|item| item.grow > 0.0) {
            // Growing stops at each item's maximum, and the rest goes to the other items.
            // https://drafts.csswg.org/css-flexbox-1/#resolve-flexible-lengths
            let flexible = items
                .iter()
                .map(|item| FlexibleSize {
                    base: item.basis,
                    minimum: 0.0,
                    maximum: self.flex_row_item_maximum(item, width),
                    grow: item.grow,
                    shrink: item.shrink,
                })
                .collect::<Vec<_>>();
            return flexible_lengths::resolve(&flexible, Some(width - gap_width));
        }
        if free < 0.0 {
            let total_shrink = items
                .iter()
                .map(|item| item.shrink * item.basis)
                .sum::<f32>();
            if total_shrink > 0.0 {
                for (size, item) in sizes.iter_mut().zip(items) {
                    let shrink = -free * item.shrink * item.basis / total_shrink;
                    *size = (*size - shrink).max(1.0);
                }
            }
        }
        sizes
    }
}

/// What the lines of a row container have in common.
struct FlexRow<'a> {
    x: f32,
    width: f32,
    gap: f32,
    containing_height: Option<f32>,
    cross: super::CrossConstraints,
    style: &'a ComputedStyle,
}

/// Breaks items into lines, in order. Each line has at least one item.
fn flex_lines(items: &[FlexItem], width: f32, gap: f32, wrap: bool) -> Vec<std::ops::Range<usize>> {
    // Percentage and calc() item sizes commonly divide a row into equal shares.
    // Their independently rounded f32 outer sizes can add up a few ULPs wider than
    // the same containing block even though the CSS sizes mathematically fit. Layout
    // engines operate on subpixel units, so do not create a new flex line for noise
    // below one CSS subpixel.
    const LINE_FIT_TOLERANCE: f32 = 1.0 / 64.0;
    let mut lines = Vec::new();
    let mut start = 0;
    let mut line_width = 0.0_f32;
    for (index, item) in items.iter().enumerate() {
        if index > start {
            let next_width = line_width + gap + item.basis;
            if wrap && next_width > width + LINE_FIT_TOLERANCE {
                lines.push(start..index);
                start = index;
                line_width = 0.0;
            } else {
                line_width += gap;
            }
        }
        line_width += item.basis;
    }
    if start < items.len() {
        lines.push(start..items.len());
    }
    lines
}
