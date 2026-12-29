//! Automatic minimum sizes of row items. Expected widths were measured in Chrome.
//! https://drafts.csswg.org/css-flexbox-1/#min-size-auto

use super::*;
use crate::engine::layout::test_support::FixedMeasurer;

/// The widths of the items in a 500 px row.
fn row_widths(items: &str) -> Vec<f32> {
    let page = Page::parse(
        &format!(
            "<style>body {{ margin: 0 }}
             main {{ display: flex; width: 500px; align-items: flex-start }}
             b {{ display: block; height: 5px }}</style><main>{items}</main>"
        ),
        "https://example.com/",
    );
    let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    let row = page.dom.elements_named("main").next().unwrap();
    row.children
        .borrow()
        .iter()
        .filter(|node| node.element().is_some())
        .map(|node| output.node_bounds[&node.id()].width)
        .collect()
}

fn assert_row(items: &str, expected: &[f32]) {
    let widths = row_widths(items);
    assert!(
        widths.len() == expected.len()
            && widths
                .iter()
                .zip(expected)
                .all(|(actual, expected)| (actual - expected).abs() < 0.6),
        "{items}\n expected {expected:?}, got {widths:?}"
    );
}

#[test]
fn items_do_not_shrink_below_their_content() {
    assert_row(
        r#"<div><b style="width:240px"></b></div><div style="width:100%"></div>"#,
        &[240.0, 260.0],
    );
    assert_row(
        r#"<div style="width:400px"><b style="width:300px"></b></div><div style="width:400px"></div>"#,
        &[300.0, 200.0],
    );
    // The content inside a nested row counts as well.
    assert_row(
        r#"<div style="display:flex"><b style="width:300px;flex-shrink:0"></b></div><div style="width:400px"></div>"#,
        &[300.0, 200.0],
    );
}

#[test]
fn a_growing_item_is_at_least_as_wide_as_its_content() {
    assert_row(
        r#"<div style="flex:1"><b style="width:350px"></b></div><div style="flex:1"></div>"#,
        &[350.0, 150.0],
    );
}

#[test]
fn own_sizes_and_scrolling_limit_the_automatic_minimum() {
    // A definite width below the content's is the minimum.
    assert_row(
        r#"<div style="width:200px"><b style="width:350px"></b></div><div style="width:400px"></div>"#,
        &[200.0, 300.0],
    );
    assert_row(
        r#"<div style="min-width:0;width:400px"><b style="width:300px"></b></div><div style="width:400px"></div>"#,
        &[250.0, 250.0],
    );
    assert_row(
        r#"<div style="overflow:hidden;width:400px"><b style="width:300px"></b></div><div style="width:400px"></div>"#,
        &[250.0, 250.0],
    );
}

#[test]
fn padding_does_not_take_part_in_shrinking() {
    // 550 px have to fit in 500 px, and only the 200 px and 250 px of content can give way.
    assert_row(
        r#"<div style="width:200px;padding:0 50px"></div><div style="width:250px"></div>"#,
        &[277.8, 222.2],
    );
}

/// GitHub keeps the avatar in its commit row whole this way.
#[test]
fn a_content_keyword_minimum_keeps_an_item_whole() {
    let image = r#"<i style="font-style:normal"><img width="20" height="20" style="max-width:100%;margin-right:9px"></i>"#;
    let filler = r#"<div style="flex:none;width:490px"></div>"#;
    assert_row(
        &format!(r#"<a style="min-width:max-content">{image}</a>{filler}"#),
        &[29.0, 490.0],
    );
    let words = r#"<b style="float:left;width:40px"></b><b style="float:left;width:30px"></b>"#;
    assert_row(
        &format!(r#"<div style="min-width:max-content;width:5px">{words}</div>{filler}"#),
        &[70.0, 490.0],
    );
    assert_row(
        &format!(r#"<div style="min-width:min-content;width:5px">{words}</div>{filler}"#),
        &[40.0, 490.0],
    );
}
