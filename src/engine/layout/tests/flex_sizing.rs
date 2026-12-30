use super::*;
use crate::engine::layout::test_support::FixedMeasurer;

#[test]
fn column_cross_axis_stretch_does_not_expand_empty_spacers_vertically() {
    for direction in ["column", "column-reverse"] {
        let page = Page::parse(
            &format!(
                r#"<style>
              body {{ margin: 0 }}
              main {{ display: flex; flex-direction: {direction}; width: 240px; height: 300px }}
              #content > div {{ height: 20px }}
            </style><main><div id=spacer></div><div id=content><div>Navigation</div></div></main>"#
            ),
            "https://example.com/",
        );
        let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
        for (id, expected_height) in [("spacer", 0.0), ("content", 20.0)] {
            let node = page
                .dom
                .elements_named("div")
                .find(|node| node.attr("id").as_deref() == Some(id))
                .unwrap();
            let rect = output.node_bounds[&node.id()];
            assert_eq!(rect.height, expected_height, "{direction} {id}: {rect:?}");
            assert_eq!(rect.width, 240.0, "{direction} {id}: {rect:?}");
        }
    }
}

#[test]
fn row_cross_axis_stretch_still_fills_the_container_height() {
    for direction in ["row", "row-reverse"] {
        let page = Page::parse(
            &format!(
                r#"<style>body {{ margin: 0 }}
              main {{ display: flex; flex-direction: {direction}; width: 240px; height: 300px }}
              div {{ width: 40px }}
            </style><main><div></div></main>"#
            ),
            "https://example.com/",
        );
        let node = page.dom.elements_named("div").next().unwrap();
        let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
        assert_eq!(output.node_bounds[&node.id()].height, 300.0, "{direction}");
    }
}

#[test]
fn uses_the_resolved_flex_main_size_without_applying_percentage_width_twice() {
    let page = Page::parse(
        r#"<style>
            body { margin: 0 }
            .row { display: flex; width: 400px }
            .image { display: flex; width: 62.5%; padding-right: 8px; flex: 0 0 auto }
            .thumbnail { display: block; position: relative; width: 100%; height: 0;
                         padding-top: 56.25%; overflow: hidden }
            .metadata { width: 300px; flex-shrink: 1 }
        </style>
        <div class=row>
          <a id=image class=image><span id=thumbnail class=thumbnail></span></a>
          <div class=metadata>metadata that may shrink</div>
        </div>"#,
        "https://example.com/",
    );
    let image = page
        .dom
        .elements_named("a")
        .find(|node| node.attr("id").as_deref() == Some("image"))
        .unwrap();
    let thumbnail = page
        .dom
        .elements_named("span")
        .find(|node| node.attr("id").as_deref() == Some("thumbnail"))
        .unwrap();

    let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    let image_rect = output.node_bounds[&image.id()];
    let thumbnail_rect = output.node_bounds[&thumbnail.id()];

    // The flex base size is 62.5% of 400px plus 8px padding. Passing 258px back as
    // a new percentage basis would incorrectly resolve the item to 169.25px.
    assert!((image_rect.width - 258.0).abs() < 0.01, "{image_rect:?}");
    assert!(
        (thumbnail_rect.width - 250.0).abs() < 0.01,
        "{thumbnail_rect:?}"
    );
    assert!(
        (thumbnail_rect.height - 140.625).abs() < 0.01,
        "{thumbnail_rect:?}"
    );
}

#[test]
fn resolves_inline_replaced_percentages_against_a_definite_containing_block() {
    let mut page = Page::parse(
        r#"<style>
            body { margin: 0 }
            .host { display: block; position: relative; width: 250px; height: 140px }
            img { display: inline-block; width: 100%; height: 100% }
        </style>
        <div class=host><img src="/thumbnail.jpg"></div>"#,
        "https://example.com/",
    );
    page.images.insert(
        "https://example.com/thumbnail.jpg".into(),
        crate::engine::page::DecodedImage {
            width: 336,
            height: 188,
            bgra: vec![0; 336 * 188 * 4].into(),
        },
    );
    let image = page.dom.elements_named("img").next().unwrap();

    let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    let rect = output.node_bounds[&image.id()];

    assert_eq!(rect.width, 250.0);
    assert_eq!(rect.height, 140.0);
    assert!(output.items.iter().any(
        |item| matches!(item, DisplayItem::Image { rect, .. } if *rect == output.node_bounds[&image.id()])
    ));
}

#[test]
fn keeps_subpixel_equal_share_flex_items_on_the_same_line() {
    let page = Page::parse(
        r#"<style>
            body { margin: 0 }
            .row { display: flex; flex-wrap: wrap; width: 1610.4px }
            .item { width: 520.8px; height: 20px; margin: 0 8px; flex: 0 0 auto }
        </style>
        <div class=row>
          <div id=first class=item></div>
          <div id=second class=item></div>
          <div id=third class=item></div>
        </div>"#,
        "https://example.com/",
    );
    let items = page
        .dom
        .elements_named("div")
        .filter(|node| node.attr("id").is_some())
        .collect::<Vec<_>>();

    let output = layout_page(&page, 1897.0, 936.0, &mut FixedMeasurer);
    let first = output.node_bounds[&items[0].id()];
    let second = output.node_bounds[&items[1].id()];
    let third = output.node_bounds[&items[2].id()];

    assert_eq!(first.y, second.y);
    assert_eq!(second.y, third.y);
    assert!(first.x < second.x && second.x < third.x);
}

#[test]
fn growing_row_items_stop_at_their_maximum_and_pass_on_the_rest() {
    let page = Page::parse(
        r#"<style>body{margin:0}main{display:flex;width:300px;gap:10px}
          i{display:block;flex:1;height:5px}.capped{max-width:40px}</style>
          <main><i class="capped"></i><i class="capped"></i><i></i></main>"#,
        "https://example.test/",
    );
    let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    let widths = page
        .dom
        .elements_named("i")
        .map(|node| output.node_bounds[&node.id()].width)
        .collect::<Vec<_>>();
    assert_eq!(widths, [40.0, 40.0, 200.0]);
}

#[test]
fn capped_row_items_leave_their_free_space_unused() {
    let page = Page::parse(
        r#"<style>body{margin:0}main{display:flex;width:300px}
          i{display:block;flex:1;height:5px;max-width:40px}</style>
          <main><i></i><i></i></main>"#,
        "https://example.test/",
    );
    let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    let last = page.dom.elements_named("i").last().unwrap();
    assert_eq!(output.node_bounds[&last.id()].x, 40.0);
}

#[test]
fn a_fractional_grow_sum_takes_only_that_share_of_the_free_space() {
    let page = Page::parse(
        r#"<style>body{margin:0}main{display:flex;width:300px}
          i{display:block;flex:.5 0 100px;height:5px}</style><main><i></i></main>"#,
        "https://example.test/",
    );
    let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    let item = page.dom.elements_named("i").next().unwrap();
    assert_eq!(output.node_bounds[&item.id()].width, 200.0);
}

#[test]
fn nested_inline_blocks_contribute_their_max_content_to_a_flex_item() {
    // MDN's "In this article" list: a flex item holding a grid list of inline-block
    // links. The item's max-content width is its longest link on one line.
    let page = Page::parse(
        "<style>body{margin:0}main{display:flex;width:400px}ul{display:grid;list-style:none;margin:0;padding:0}a{display:inline-block;padding:4px 8px;margin-left:2px}</style><main><nav><ul><li><a>Grid layout in action</a></li><li><a>Spec</a></li></ul></nav></main>",
        "https://example.com/",
    );
    let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    let nav = output.node_bounds[&page.dom.elements_named("nav").next().unwrap().id()];
    let link = output.node_bounds[&page.dom.elements_named("a").next().unwrap().id()];
    assert_eq!(nav.width, 186.0, "{nav:?}");
    assert_eq!((link.width, link.height), (184.0, 27.2), "{link:?}");
}

#[test]
fn percentage_width_inside_an_inline_flex_item_does_not_widen_its_content_contribution() {
    // MDN's live-example "Play" button: an inline-flex host in a `justify-content: end` header
    // whose inner link is `width: 100%`. While the host's max-content width is computed, that
    // percentage is cyclic and behaves as `auto` (css-sizing-3 §5.2.1); it then fills the host.
    let page = Page::parse(
        "<style>body{margin:0}header{display:flex;justify-content:end;width:400px}span{display:inline-flex}a{box-sizing:border-box;width:100%;padding:0 8px}</style><header><span><a>Play</a></span></header>",
        "https://example.com/",
    );
    let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    let host = output.node_bounds[&page.dom.elements_named("span").next().unwrap().id()];
    let link = output.node_bounds[&page.dom.elements_named("a").next().unwrap().id()];
    assert_eq!((host.x, host.width), (352.0, 48.0), "{host:?}");
    assert_eq!((link.x, link.width), (352.0, 48.0), "{link:?}");
}

#[test]
fn a_fixed_width_inside_an_item_limits_what_long_text_asks_for() {
    let page = Page::parse(
        "<style>body{margin:0}main{display:flex;width:600px}section{flex:1 1 0;min-width:1px}\
         aside{display:flex}aside div{width:200px}</style><main><section>content</section>\
         <aside><div>a description that is much longer than two hundred pixels when it stays on \
         a single line</div></aside></main>",
        "https://example.com/",
    );
    let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    let width = |name: &str| {
        let node = page.dom.elements_named(name).next().unwrap();
        output.node_bounds[&node.id()].width
    };
    assert_eq!((width("section"), width("aside")), (400.0, 200.0));
}

#[test]
fn a_percentage_child_does_not_widen_an_item_beyond_its_contents() {
    let page = Page::parse(
        "<style>body{margin:0}main{display:flex;width:600px}.full{width:100%}\
         .row{display:flex}</style><main><section><div class=full>main</div></section>\
         <aside><div class='full row'><p>main</p></div></aside><b>main</b></main>",
        "https://example.com/",
    );
    let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    let width = |name: &str| {
        let node = page.dom.elements_named(name).next().unwrap();
        output.node_bounds[&node.id()].width
    };
    assert_eq!(width("section"), width("b"));
    assert_eq!(width("aside"), width("b"));
}

#[test]
fn an_input_fills_the_height_of_an_automatic_row() {
    for (style, stretches) in [
        ("", true),
        ("align-self:center", false),
        ("height:20px", false),
    ] {
        let page = Page::parse(
            &format!(
                "<style>body{{margin:0}}main{{display:flex;min-height:50px}}\
                 input{{border:0;padding:0;{style}}}</style><main><input value=typed></main>"
            ),
            "https://example.com/",
        );
        let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
        let node = page.dom.elements_named("input").next().unwrap();
        let height = output.node_bounds[&node.id()].height;
        assert_eq!(height == 50.0, stretches, "{style}: {height}");
    }
}

/// Twitch puts a channel's picture, in a box of a fixed size, inside a link.
#[test]
fn a_block_inside_an_inline_element_contributes_its_own_width() {
    for wrapper in ["a", "div"] {
        let page = Page::parse(
            &format!(
                r#"<style>
              body {{ margin: 0 }}
              main {{ display: flex; width: 600px }}
              #rest {{ width: 100% }}
              .picture {{ width: 64px; height: 64px }}
            </style><main><section><{wrapper}><div><div class=picture>
              <span>A text that is wider than the picture</span></div></div></{wrapper}></section>
              <div id=rest></div></main>"#
            ),
            "https://example.com/",
        );
        let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
        let item = page.dom.elements_named("section").next().unwrap();
        // It cannot shrink below the picture, so the other item gives up the space.
        assert_eq!(output.node_bounds[&item.id()].width, 64.0, "{wrapper}");
    }
}
