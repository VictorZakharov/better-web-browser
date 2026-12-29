use super::*;
use crate::engine::layout::test_support::FixedMeasurer;

fn cell_widths(table: &str) -> Vec<f32> {
    let page = Page::parse(
        &format!(
            "<style>body{{margin:0}}table{{table-layout:fixed;width:400px;border-spacing:0}}\
             td,th{{padding:0}}</style>{table}"
        ),
        "https://example.test/",
    );
    let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    page.dom
        .elements_named("td")
        .map(|cell| output.node_bounds[&cell.id()].width)
        .collect()
}

#[test]
fn the_first_row_decides_and_other_columns_share_the_rest() {
    let widths = cell_widths(
        "<table><tr><td style='width:40%'>a<td>b<td style='width:60px'>c\
         <tr><td>a<td>a very long line of text that does not widen its column<td>c</table>",
    );
    assert_eq!(widths, [160.0, 180.0, 60.0, 160.0, 180.0, 60.0]);
}

#[test]
fn column_elements_come_before_the_first_row() {
    let widths = cell_widths(
        "<table><colgroup><col style='width:100px'><col span=2 width=50></colgroup>\
         <tr><td style='width:10px'>a<td>b<td>c<td>d</table>",
    );
    assert_eq!(widths, [100.0, 50.0, 50.0, 200.0]);
}

#[test]
fn columns_with_widths_grow_when_no_other_column_can() {
    let widths =
        cell_widths("<table><tr><td style='width:50px'>a<td style='width:150px'>b</table>");
    assert_eq!(widths, [100.0, 300.0]);
}

#[test]
fn a_spanning_cell_divides_its_width() {
    let widths = cell_widths(
        "<table><tr><td colspan=2 style='width:200px'>a<td>b<tr><td>c<td>d<td>e</table>",
    );
    assert_eq!(widths, [200.0, 200.0, 100.0, 100.0, 200.0]);
}

#[test]
fn a_table_without_a_width_keeps_automatic_layout() {
    let widths = cell_widths("<table style='width:auto'><tr><td>a<td>much longer text</table>");
    assert!(widths[1] > widths[0], "{widths:?}");
}
