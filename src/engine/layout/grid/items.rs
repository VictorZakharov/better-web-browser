//! Grid layout proper: sizes the rows from the items, then lays each item out in its area.
use super::*;

/// A grid whose columns are resolved, ready to size its rows.
struct UsedGrid<'a> {
    x: f32,
    containing_height: Option<f32>,
    style: &'a ComputedStyle,
    structure: GridStructure,
    columns: Vec<f32>,
}

impl UsedGrid<'_> {
    fn cell(&self, item: &GridItemPlacement) -> (f32, f32) {
        grid_cell(&self.columns, self.structure.column_gap, item)
    }
}

/// An item measured while its rows were being sized.
struct MeasuredItem {
    index: usize,
    x: f32,
    width: f32,
    used_inline_size: Option<UsedInlineSize>,
    height: f32,
}

/// `(first row, row past the end, height)` of what an item asks of the rows it spans.
type RowContribution = (usize, usize, f32);

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(in crate::engine::layout) fn layout_grid(
        &mut self,
        node: &NodeRef,
        x: f32,
        y: f32,
        width: f32,
        containing_height: Option<f32>,
        style: &ComputedStyle,
    ) -> f32 {
        let structure = self.adopted_grid_structure(node, style, width);
        let columns = self.intrinsic_grid_columns(
            &structure.column_tracks,
            &structure.placements,
            width,
            structure.column_gap,
            style.font_size,
        );
        let row_count = structure
            .placements
            .iter()
            .map(|placement| placement.row_end)
            .max()
            .unwrap_or(0)
            .max(structure.row_tracks.len());
        if row_count == 0 {
            return y;
        }
        let grid = UsedGrid {
            x,
            containing_height,
            style,
            structure,
            columns,
        };
        let (row_heights, items) = self.size_grid_rows(&grid, row_count);
        let bottom = y
            + row_heights.iter().sum::<f32>()
            + grid.structure.row_gap * row_count.saturating_sub(1) as f32;
        // A block-size probe keeps only the block size, which the rows already fix: laying the
        // items out again at their final size would be discarded. Nested grids probed this way
        // laid each level's items out twice per enclosing probe (Wikipedia's page grids).
        if !self.emit_paint && !self.retain_fragments {
            return bottom;
        }
        for item in items {
            self.place_grid_item(&grid, &row_heights, y, item);
        }
        bottom
    }

    /// The grid's own structure, with the rows its parent resolved when it is a row subgrid.
    /// Only a parent grid's final layout supplies rows. Elsewhere the value acts as `none`.
    fn adopted_grid_structure(
        &mut self,
        node: &NodeRef,
        style: &ComputedStyle,
        width: f32,
    ) -> GridStructure {
        let adopted = is_row_subgrid(style)
            .then(|| self.subgrid_rows.get(&node.id()).cloned())
            .flatten();
        let span = adopted.as_ref().map(|rows| rows.heights.len());
        let mut structure = self.grid_structure(node, style, width, span);
        if let Some(rows) = adopted {
            // Exact used sizes, so the fixed-track path reproduces the parent's rows.
            structure.row_tracks = rows
                .heights
                .iter()
                .map(|height| GridTrack::Fixed(Length::Px(*height)))
                .collect();
            structure.row_gap = rows.gap;
        }
        structure
    }

    /// A subgrid contributes its items to the rows they occupy, not one box over its span.
    fn subgrid_contributions(&mut self, grid: &UsedGrid<'_>) -> Vec<RowContribution> {
        let mut contributions = Vec::new();
        for item in &grid.structure.placements {
            if is_row_subgrid(self.styles.get(&item.node)) {
                let (_, cell_width) = grid.cell(item);
                let span = item.row_end - item.row;
                contributions.extend(
                    self.subgrid_row_contributions(&item.node, cell_width, span)
                        .into_iter()
                        .map(|(row, row_end, height)| (item.row + row, item.row + row_end, height)),
                );
            }
        }
        contributions
    }

    fn size_grid_rows(
        &mut self,
        grid: &UsedGrid<'_>,
        row_count: usize,
    ) -> (Vec<f32>, Vec<MeasuredItem>) {
        let tracks = &grid.structure.row_tracks;
        let mut contributions = self.subgrid_contributions(grid);
        let mut row_heights = vec![0.0; row_count];
        let mut items = Vec::new();
        for (row, row_height) in row_heights.iter_mut().enumerate() {
            let track = tracks.get(row);
            let track_height = track
                .map(|track| resolve_grid_row_minimum(track, &self.viewport, grid.style.font_size))
                .unwrap_or(0.0);
            let natural_height = self.measure_grid_row(grid, row, &mut contributions, &mut items);
            let fixed = rows::is_fixed(track)
                || (grid.containing_height.is_some() && rows::has_fixed_minimum(track));
            *row_height = if fixed {
                track_height
            } else {
                track_height.max(natural_height)
            };
        }
        rows::resolve(
            tracks,
            &mut row_heights,
            &contributions,
            grid.structure.row_gap,
            grid.containing_height,
            grid.style.align_content.stretches_tracks(),
        );
        (row_heights, items)
    }

    /// Measures the items that start in `row`. Returns the tallest content of that row alone.
    fn measure_grid_row(
        &mut self,
        grid: &UsedGrid<'_>,
        row: usize,
        contributions: &mut Vec<RowContribution>,
        items: &mut Vec<MeasuredItem>,
    ) -> f32 {
        let mut natural_height = contributions
            .iter()
            .filter(|&&(start, end, _)| start == row && end == row + 1)
            .fold(0.0_f32, |tallest, &(_, _, height)| tallest.max(height));
        for (index, placement) in grid.structure.placements.iter().enumerate() {
            if placement.row != row {
                continue;
            }
            let (offset, cell_width) = grid.cell(placement);
            let (x, width, used_inline_size) = self.grid_item_inline_size(
                &placement.node,
                grid.x + offset,
                cell_width,
                grid.style.justify_items,
            );
            let height = self
                .intrinsic_block_height(
                    &placement.node,
                    width,
                    grid.containing_height,
                    used_inline_size,
                )
                .max(0.0);
            let style = self.styles.get(&placement.node);
            if matches!(style.position, Position::Absolute | Position::Fixed) {
                continue;
            }
            if !is_row_subgrid(style) {
                if placement.row_end == row + 1 {
                    natural_height = natural_height.max(height);
                }
                contributions.push((placement.row, placement.row_end, height));
            }
            items.push(MeasuredItem {
                index,
                x,
                width,
                used_inline_size,
                height,
            });
        }
        natural_height
    }

    fn place_grid_item(
        &mut self,
        grid: &UsedGrid<'_>,
        row_heights: &[f32],
        y: f32,
        measured: MeasuredItem,
    ) {
        let item = &grid.structure.placements[measured.index];
        let row_gap = grid.structure.row_gap;
        let area_y = y + row_heights[..item.row].iter().sum::<f32>() + row_gap * item.row as f32;
        let area_height = row_heights[item.row..item.row_end].iter().sum::<f32>()
            + row_gap * (item.row_end - item.row - 1) as f32;
        let style = self.styles.get(&item.node);
        let (x, width, used_inline_size) = if measured.used_inline_size.is_some()
            && style.height.has_percentage()
            && style.width == Length::Auto
            && style.aspect_ratio != AspectRatio::Auto
        {
            // The row now gives the percentage height a basis, and through the aspect ratio
            // the height gives the width.
            self.ratio_item_inline_size(
                grid.style,
                item,
                grid.x,
                &grid.columns,
                grid.structure.column_gap,
                area_height,
            )
        } else {
            (measured.x, measured.width, measured.used_inline_size)
        };
        let alignment = style.align_self.unwrap_or(grid.style.align_items);
        let content_height =
            stretched_content_height(&item.node, style, alignment, width, area_height);
        let free = (area_height - measured.height).max(0.0);
        if is_row_subgrid(style) {
            self.subgrid_rows.insert(
                item.node.id(),
                SubgridRows {
                    heights: row_heights[item.row..item.row_end].to_vec(),
                    gap: row_gap,
                },
            );
        }
        self.layout_block_with_content_height(
            &item.node,
            x,
            area_y + block_offset(style, alignment, free),
            width,
            Some(area_height),
            used_inline_size,
            content_height,
        );
    }
}

/// The content height of an item that stretches to its area, or `None` for one that does not.
fn stretched_content_height(
    node: &NodeRef,
    style: &ComputedStyle,
    alignment: AlignItems,
    width: f32,
    area_height: f32,
) -> Option<f32> {
    let stretches = alignment == AlignItems::Stretch
        && style.height == Length::Auto
        && style.margin.top != Length::Auto
        && style.margin.bottom != Length::Auto
        && !matches!(
            node.tag_name(),
            Some("img" | "video" | "svg" | "input" | "textarea" | "select")
        );
    stretches.then(|| {
        let insets = style.margin.resolve(width, style.font_size).vertical()
            + style.padding.resolve(width, style.font_size).vertical()
            + style
                .border_width
                .resolve(width, style.font_size)
                .vertical();
        (area_height - insets).max(0.0)
    })
}

/// How far an item moves down in its area. Auto margins absorb free space before alignment
/// applies. https://drafts.csswg.org/css-grid/#auto-margins
fn block_offset(style: &ComputedStyle, alignment: AlignItems, free: f32) -> f32 {
    match (
        style.margin.top == Length::Auto,
        style.margin.bottom == Length::Auto,
    ) {
        (true, true) => free / 2.0,
        (true, false) => free,
        (false, true) => 0.0,
        (false, false) => match alignment {
            AlignItems::Center => free / 2.0,
            AlignItems::End => free,
            _ => 0.0,
        },
    }
}
