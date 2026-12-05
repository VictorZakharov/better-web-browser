use super::*;
use crate::engine::layout::test_support::FixedMeasurer;

fn bounds(markup: &str) -> (RectF, RectF) {
    let page = Page::parse(markup, "https://example.test/");
    let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    let geometry =
        layout_geometry_with_style_viewport(&page, 800.0, 600.0, 800.0, &mut FixedMeasurer);
    assert_eq!(output.node_bounds, geometry.node_bounds);
    let rect = |tag| output.node_bounds[&page.dom.elements_named(tag).next().unwrap().id()];
    (rect("article"), rect("aside"))
}

#[test]
fn intrinsic_sidebar_reserves_its_width_before_fr_consumes_remaining_space() {
    let (article, aside) = bounds(
        "<style>body{margin:0}main{display:grid;width:600px;grid-template-columns:minmax(0,1fr) min-content;column-gap:20px}aside{width:196px}</style><main><article>Content</article><aside>Appearance</aside></main>",
    );
    assert_eq!(article.width, 384.0);
    assert_eq!(aside.x, 404.0);
    assert_eq!(aside.right(), 600.0);
}

#[test]
fn minmax_fixed_maximum_shrinks_to_leave_room_for_intrinsic_columns() {
    let (article, aside) = bounds(
        "<style>body{margin:0}main{display:grid;width:500px;grid-template-columns:minmax(0,400px) min-content}aside{width:200px}</style><main><article>Content</article><aside>Appearance</aside></main>",
    );
    assert_eq!(article.width, 300.0);
    assert_eq!(aside.x, 300.0);
    assert_eq!(aside.right(), 500.0);
}

#[test]
fn min_content_max_content_and_auto_are_distinct_sizing_modes() {
    for (keyword, expected) in [
        ("min-content", 32.0),
        ("max-content", 56.0),
        ("auto", 300.0),
    ] {
        let (article, _) = bounds(&format!(
            "<style>body{{margin:0}}main{{display:grid;width:400px;grid-template-columns:{keyword} 100px}}</style><main><article>AAAA BB</article><aside>Rail</aside></main>"
        ));
        assert_eq!(article.width, expected, "{keyword}");
    }
}

#[test]
fn spanned_header_does_not_assign_its_width_to_the_intrinsic_sidebar() {
    let (article, aside) = bounds(
        "<style>body{margin:0}main{display:grid;width:400px;grid-template-columns:minmax(0,1fr) min-content;grid-template-areas:'head head' 'body rail'}header{grid-area:head}article{grid-area:body}aside{grid-area:rail;width:100px}</style><main><header>A heading spanning both columns should wrap</header><article>Body</article><aside>Rail</aside></main>",
    );
    assert_eq!(article.width, 300.0);
    assert_eq!(aside.width, 100.0);
    assert_eq!(aside.right(), 400.0);
}

#[test]
fn fixed_minimum_freezes_before_redistributing_the_flex_fraction() {
    let (article, aside) = bounds(
        "<style>body{margin:0}main{display:grid;width:400px;grid-template-columns:minmax(300px,1fr) minmax(0,1fr)}</style><main><article>Body</article><aside>Rail</aside></main>",
    );
    assert_eq!(article.width, 300.0);
    assert_eq!(aside.width, 100.0);
}

#[test]
fn explicit_zero_minimum_keeps_overflowing_nested_flex_inside_fractional_tracks() {
    let (article, aside) = bounds(
        "<style>*{box-sizing:border-box}body{margin:0}main{display:grid;width:600px;grid-template-columns:2fr 1fr}article,aside{min-width:0;padding:0 20px}aside{display:flex;flex-direction:column}section{width:100%}span{display:block;width:1000px}</style><main><article><span>Wide</span></article><aside><section><span>Wide</span></section></aside></main>",
    );
    assert_eq!(article.width, 400.0);
    assert_eq!(aside.x, 400.0);
    assert_eq!(aside.width, 200.0);
    assert_eq!(aside.right(), 600.0);
}

#[test]
fn scrollable_auto_minimum_does_not_force_fractional_tracks_to_min_content() {
    let (article, aside) = bounds(
        "<style>body{margin:0}main{display:grid;width:400px;grid-template-columns:1fr 1fr}article{overflow:hidden}aside{min-width:0}span{display:block;width:800px}</style><main><article><span>Wide</span></article><aside>Rail</aside></main>",
    );
    assert_eq!(article.width, 200.0);
    assert_eq!(aside.width, 200.0);
    assert_eq!(aside.right(), 400.0);
}

#[test]
fn explicit_minimum_freezes_fraction_without_erasing_min_content_tracks() {
    let (article, aside) = bounds(
        "<style>body{margin:0}main{display:grid;width:400px;grid-template-columns:1fr 1fr}article{min-width:250px}aside{min-width:0}</style><main><article>Content</article><aside>Rail</aside></main>",
    );
    assert_eq!(article.width, 250.0);
    assert_eq!(aside.width, 150.0);
    let (article, aside) = bounds(
        "<style>body{margin:0}main{display:grid;width:400px;grid-template-columns:min-content 1fr}article{min-width:0}span{display:block;width:300px}</style><main><article><span>Wide</span></article><aside>Rail</aside></main>",
    );
    assert_eq!(article.width, 300.0);
    assert_eq!(aside.width, 100.0);
}

#[test]
fn cyclic_percentage_minimum_uses_grid_area_not_whole_container() {
    let (article, aside) = bounds(
        "<style>body{margin:0}main{display:grid;width:400px;grid-template-columns:1fr 1fr}article{min-width:75%}aside{min-width:0}</style><main><article>Content</article><aside>Rail</aside></main>",
    );
    assert_eq!(article.width, 200.0);
    assert_eq!(aside.x, 200.0);
    assert_eq!(aside.width, 200.0);
}

#[test]
fn percentage_width_input_does_not_widen_an_fr_sidebar() {
    // neolisk.blog: `320px 1fr 1fr`, the sidebar's search box is a flex row whose
    // input is `width:100%` under `max-width:928px`. A percentage-sized form control
    // contributes zero to min-content (css-sizing-3 §5.2.2 compressible replaced
    // elements), so both fr tracks stay 320px.
    let (article, aside) = bounds(
        "<style>body{margin:0}main{display:grid;width:960px;grid-template-columns:320px 1fr 1fr}article{grid-area:1/1/2/3}aside{grid-area:1/3/2/4}.search{display:flex;max-width:928px}.search input{width:100%}</style><main><article>Content</article><aside><div class=search><input></div></aside></main>",
    );
    assert_eq!(article.width, 640.0);
    assert_eq!(aside.x, 640.0);
    assert_eq!(aside.width, 320.0);
}

#[test]
fn mdn_two_sidebar_template_keeps_both_sidebars() {
    // developer.mozilla.org's reference layout: line-named tracks supplied through a
    // custom property, a `display:contents` wrapper whose children take the header and
    // body areas, and side padding.
    let markup = "<style>body{margin:0}:root{--cols:[full-start left-sidebar-start] minmax(15rem,1fr) [left-sidebar-end] 2rem [content-start] minmax(0,48rem) [content-end] 2rem [right-sidebar-start] minmax(15rem,1fr) [full-end right-sidebar-end]}main{display:grid;width:1504px;grid-template-columns:var(--cols);justify-content:space-between;padding-inline:64px;box-sizing:border-box;grid-template-areas:'left-sidebar . header . right-sidebar' 'left-sidebar . body   . right-sidebar';grid-template-rows:min-content 1fr}article{grid-area:left-sidebar}aside{grid-area:right-sidebar}.c{display:contents}header{grid-area:header}section{grid-area:body}</style><main><article>Left</article><div class=c><header>Title</header><section>Body</section></div><aside>Right</aside></main>";
    let page = Page::parse(markup, "https://example.test/");
    let output = layout_page(&page, 1504.0, 800.0, &mut FixedMeasurer);
    let rect = |tag| output.node_bounds[&page.dom.elements_named(tag).next().unwrap().id()];
    let (left, header, body, right) = (
        rect("article"),
        rect("header"),
        rect("section"),
        rect("aside"),
    );
    assert_eq!((left.x, left.width), (64.0, 272.0), "left {left:?}");
    assert_eq!(
        (header.x, header.width),
        (368.0, 768.0),
        "header {header:?}"
    );
    assert_eq!((body.x, body.width), (368.0, 768.0), "body {body:?}");
    assert_eq!((right.x, right.width), (1168.0, 272.0), "right {right:?}");
}

#[test]
fn justify_items_centres_auto_items_and_justify_self_overrides_it() {
    // MDN's header: `justify-items:center` centres the menu in its `1fr` column.
    let (menu, end) = bounds(
        "<style>body{margin:0}main{display:grid;width:400px;grid-template-columns:1fr 100px;justify-items:center}article{display:flex}aside{justify-self:end}</style><main><article>Menu</article><aside>x</aside></main>",
    );
    assert_eq!((menu.x, menu.width), (134.0, 32.0), "{menu:?}");
    assert_eq!((end.x, end.width), (392.0, 8.0), "{end:?}");
    let (menu, stretched) = bounds(
        "<style>body{margin:0}main{display:grid;width:400px;grid-template-columns:1fr 100px;place-items:start center}aside{justify-self:stretch}</style><main><article>Menu</article><aside>x</aside></main>",
    );
    assert_eq!((menu.x, menu.width), (134.0, 32.0), "{menu:?}");
    assert_eq!(
        (stretched.x, stretched.width),
        (300.0, 100.0),
        "{stretched:?}"
    );
}
