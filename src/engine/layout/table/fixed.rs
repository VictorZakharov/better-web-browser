//! Fixed table layout: the table's width, its columns and its first row decide the column widths,
//! never the contents.
//! https://www.w3.org/TR/CSS22/tables.html#fixed-table-layout
use super::{grid::Grid, *};

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    /// Whether the table uses fixed layout, which needs a width of its own.
    pub(super) fn has_fixed_columns(&self, node: &NodeRef) -> bool {
        let style = self.styles.get(node);
        style.table_layout_fixed && style.width != Length::Auto
    }

    /// The width that a column element or a cell in the first row gives each column.
    pub(super) fn specified_columns(
        &self,
        node: &NodeRef,
        grid: &Grid,
        available: f32,
        spacing: f32,
    ) -> Vec<Option<f32>> {
        let mut columns = vec![None; grid.columns];
        let mut next = 0;
        for column in self.column_elements(node) {
            let span = grid::span(&column, "span", 1000).max(1);
            let end = (next + span).min(grid.columns);
            columns[next..end].fill(self.specified_width(&column, available));
            next = end;
        }
        for cell in grid.cells.iter().filter(|cell| cell.row == 0) {
            let Some(width) = self.specified_width(&cell.node, available) else {
                continue;
            };
            let gaps = spacing * (cell.columns - 1) as f32;
            let share = (width - gaps).max(0.0) / cell.columns as f32;
            for column in &mut columns[cell.column..cell.column + cell.columns] {
                column.get_or_insert(share);
            }
        }
        columns
    }

    fn column_elements(&self, node: &NodeRef) -> Vec<NodeRef> {
        let mut columns = Vec::new();
        for child in self.styles.children(node) {
            match self.styles.get(&child).display {
                Display::TableColumn => columns.push(child),
                Display::TableColumnGroup => {
                    let members = self.styles.children(&child).into_iter();
                    columns.extend(
                        members.filter(|member| {
                            self.styles.get(member).display == Display::TableColumn
                        }),
                    );
                }
                _ => {}
            }
        }
        columns
    }

    fn specified_width(&self, node: &NodeRef, available: f32) -> Option<f32> {
        let style = self.styles.get(node);
        let length = columns::specified_length(node, style);
        let insets = if style.display == Display::TableColumn || length.has_percentage() {
            0.0
        } else {
            style
                .padding
                .resolve(available, style.font_size)
                .horizontal()
                + style
                    .border_width
                    .resolve(available, style.font_size)
                    .horizontal()
        };
        resolve_outer_size(length, available, style.font_size, insets, style.box_sizing)
            .map(|width| width.max(insets))
    }
}

/// Columns without a width share what the others leave. Without such columns, all of them grow.
pub(super) fn used_widths(columns: &[Option<f32>], available: f32) -> Vec<f32> {
    let specified = columns.iter().flatten().sum::<f32>();
    let extra = (available - specified).max(0.0);
    let automatic = columns.iter().filter(|column| column.is_none()).count();
    let count = columns.len().max(1) as f32;
    columns
        .iter()
        .map(|column| match column {
            None => extra / automatic as f32,
            Some(width) if automatic > 0 => *width,
            Some(width) if specified > 0.0 => width + extra * width / specified,
            Some(_) => extra / count,
        })
        .collect()
}
