use super::*;
mod anonymous;
mod columns;
mod intrinsic;
mod items;
mod limits;
mod placement;
mod rows;
mod subgrid;
pub(super) use subgrid::SubgridRows;
use subgrid::is_row_subgrid;

/// The tracks, gutters and item placements a grid resolves before sizing any track.
struct GridStructure {
    column_tracks: Vec<GridTrack>,
    row_tracks: Vec<GridTrack>,
    column_gap: f32,
    row_gap: f32,
    placements: Vec<GridItemPlacement>,
}

/// An item's horizontal offset within the grid, and the width of its area.
fn grid_cell(columns: &[f32], gap: f32, item: &GridItemPlacement) -> (f32, f32) {
    let offset = columns[..item.column].iter().sum::<f32>() + gap * item.column as f32;
    let width = columns[item.column..item.column_end].iter().sum::<f32>()
        + gap * item.column_end.saturating_sub(item.column + 1) as f32;
    (offset, width)
}

fn aligned_inline_size(
    alignment: AlignItems,
    cell_x: f32,
    cell_width: f32,
    item_width: f32,
) -> (f32, f32, Option<UsedInlineSize>) {
    let free_space = (cell_width - item_width).max(0.0);
    let offset = match alignment {
        AlignItems::Center => free_space / 2.0,
        AlignItems::End => free_space,
        AlignItems::Start | AlignItems::Stretch => 0.0,
    };
    (
        cell_x + offset,
        item_width,
        Some(UsedInlineSize {
            outer: item_width,
            percentage_basis: cell_width,
        }),
    )
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    /// `subgrid_span` is the number of parent rows a row subgrid adopts as its explicit rows.
    fn grid_structure(
        &mut self,
        node: &NodeRef,
        style: &ComputedStyle,
        width: f32,
        subgrid_span: Option<usize>,
    ) -> GridStructure {
        let template = parse_grid_template_areas(&style.grid_template_areas);
        let mut column_tracks = parse_grid_tracks(&style.grid_template_columns);
        zoom_grid_tracks(&mut column_tracks, style, &self.viewport);
        if let Some(template) = &template {
            column_tracks.resize(template.column_count.min(MAX_GRID_TRACKS), GridTrack::Auto);
        }
        let mut row_tracks = parse_grid_tracks(&style.grid_template_rows);
        zoom_grid_tracks(&mut row_tracks, style, &self.viewport);
        if let Some(template) = &template {
            row_tracks.resize(template.row_count.min(MAX_GRID_TRACKS), GridTrack::Auto);
        }
        if let Some(span) = subgrid_span {
            row_tracks = vec![GridTrack::Auto; span.min(MAX_GRID_TRACKS)];
        }
        let column_gap = style
            .grid_column_gap
            .resolve(width, style.font_size)
            .unwrap_or(0.0)
            .max(0.0);
        let row_gap = style
            .grid_row_gap
            .resolve(width, style.font_size)
            .unwrap_or(0.0)
            .max(0.0);
        let mut placements = self.grid_placements(
            node,
            column_tracks.len(),
            row_tracks.len(),
            style,
            template.as_ref(),
        );
        if let Some(span) = subgrid_span {
            subgrid::clamp_rows(&mut placements, span);
        }
        let mut auto_columns = parse_grid_tracks(&style.grid_auto_columns);
        let mut auto_rows = parse_grid_tracks(&style.grid_auto_rows);
        zoom_grid_tracks(&mut auto_columns, style, &self.viewport);
        zoom_grid_tracks(&mut auto_rows, style, &self.viewport);
        let column_count = placements
            .iter()
            .map(|item| item.column_end)
            .max()
            .unwrap_or(1)
            .max(column_tracks.len());
        let row_count = placements
            .iter()
            .map(|item| item.row_end)
            .max()
            .unwrap_or(0)
            .max(row_tracks.len());
        placement::extend_tracks(&mut column_tracks, &auto_columns, column_count);
        placement::extend_tracks(&mut row_tracks, &auto_rows, row_count);
        GridStructure {
            column_tracks,
            row_tracks,
            column_gap,
            row_gap,
            placements,
        }
    }

    /// An item's left edge, outer width and used inline size within its area.
    fn grid_item_inline_size(
        &mut self,
        item: &NodeRef,
        cell_x: f32,
        cell_width: f32,
        justify_items: AlignItems,
    ) -> (f32, f32, Option<UsedInlineSize>) {
        let child_style = self.styles.get(item);
        match child_style.justify_self.unwrap_or(justify_items) {
            AlignItems::Stretch => (cell_x, cell_width, None),
            alignment => {
                // A non-stretch grid item with an automatic inline size is fit-content.
                // Reuse the flex intrinsic contribution calculation: it resolves an
                // explicit width when present and otherwise measures the composed subtree.
                // https://drafts.csswg.org/css-grid/#grid-item-sizing
                let item_width = self
                    .flex_item_basis(item, child_style, cell_width)
                    .min(cell_width)
                    .max(0.0);
                aligned_inline_size(alignment, cell_x, cell_width, item_width)
            }
        }
    }

    fn ratio_item_inline_size(
        &mut self,
        container: &ComputedStyle,
        item: &GridItemPlacement,
        x: f32,
        columns: &[f32],
        gap: f32,
        area_height: f32,
    ) -> (f32, f32, Option<UsedInlineSize>) {
        let (offset, cell_width) = grid_cell(columns, gap, item);
        let style = self.styles.get(&item.node);
        let padding = style.padding.resolve(cell_width, style.font_size);
        let border = style.border_width.resolve(cell_width, style.font_size);
        let width = aspect_ratio::automatic_outer_width(
            style,
            Some(area_height),
            &self.viewport,
            padding.horizontal() + border.horizontal(),
            padding.vertical() + border.vertical(),
        )
        .unwrap_or(0.0)
            + style
                .margin
                .resolve(cell_width, style.font_size)
                .horizontal();
        let alignment = style.justify_self.unwrap_or(container.justify_items);
        aligned_inline_size(alignment, x + offset, cell_width, width)
    }
}
