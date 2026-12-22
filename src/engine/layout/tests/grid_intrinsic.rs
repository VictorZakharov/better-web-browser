//! Shrink-to-fit grids, and items sized through their row.
use super::*;
use crate::engine::layout::test_support::FixedMeasurer;

fn boxes(css: &str, markup: &str, ids: &[&str]) -> Vec<RectF> {
    let page = Page::parse(
        &format!("<style>body{{margin:0}}{css}</style>{markup}"),
        "https://example.test/",
    );
    let layout = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    ids.iter()
        .map(|id| {
            let node = Node::descendants(&page.dom.document)
                .find(|node| node.attr("id").as_deref() == Some(id))
                .unwrap();
            layout.node_bounds[&node.id()]
        })
        .collect()
}

#[test]
fn a_shrink_to_fit_grid_is_as_wide_as_its_columns() {
    // Both items share the second column, so its width is the wider one, not their sum.
    let css = "main{display:flex}#g{display:grid;grid-template-columns:9px auto;column-gap:10px}\
               i{grid-column:2;width:60px}b{grid-column:2;width:70px}";
    let bounds = boxes(css, "<main><div id=g><i></i><b></b></div></main>", &["g"]);
    assert_eq!(bounds[0].width, 89.0);
    let floated = css.replace("main{display:flex}#g{", "#g{float:left;");
    let bounds = boxes(
        &floated,
        "<main><div id=g><i></i><b></b></div></main>",
        &["g"],
    );
    assert_eq!(bounds[0].width, 89.0);
}

#[test]
fn equal_flexible_columns_all_fit_the_widest_content() {
    let bounds = boxes(
        "#g{position:absolute;display:grid;grid-template-columns:1fr 1fr;column-gap:10px}\
         i{width:60px}b{width:70px}",
        "<div id=g><i></i><b id=b></b></div>",
        &["g", "b"],
    );
    assert_eq!((bounds[0].width, bounds[1].x), (150.0, 80.0));
}

#[test]
fn a_percentage_height_in_a_row_gives_an_automatic_width_through_the_ratio() {
    let css = "main{display:grid;grid-template-columns:200px;height:80px;align-items:center}\
               #a{aspect-ratio:2;height:50%;justify-self:start}";
    let bounds = boxes(css, "<main><div id=a></div></main>", &["a"]);
    let rect = bounds[0];
    assert_eq!(
        (rect.x, rect.y, rect.width, rect.height),
        (0.0, 20.0, 80.0, 40.0)
    );
    let ended = css.replace("start", "end");
    assert_eq!(
        boxes(&ended, "<main><div id=a></div></main>", &["a"])[0].x,
        120.0
    );
}
