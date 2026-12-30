use super::super::super::*;
use crate::engine::layout::test_support::FixedMeasurer;

/// Boxes of the elements with these ids, after `rounds` layouts of the same page.
fn bounds<const N: usize>(source: &str, ids: [&str; N], rounds: usize) -> [RectF; N] {
    let page = Page::parse(
        &format!("<style>body{{margin:0}}</style>{source}"),
        "https://example.test/",
    );
    let mut output = LayoutOutput::default();
    for _ in 0..rounds {
        output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    }
    ids.map(|id| {
        let node = Node::descendants(&page.dom.document)
            .find(|node| node.attr("id").as_deref() == Some(id))
            .unwrap();
        output.node_bounds[&node.id()]
    })
}

/// Twitch's emote and Bits buttons: at the bottom of a positioned box that is as tall as its
/// text field, inside a static wrapper.
const PINNED: &str = "<div style='height:500px'><div style='position:relative;margin-top:20px'>\
    <div><div style='height:40px'></div>\
    <div id=a style='position:absolute;right:0;bottom:0;width:30px;height:10px'></div>\
    </div></div></div>";

#[test]
fn a_nested_box_is_pinned_to_the_bottom_of_an_automatic_height() {
    for rounds in [1, 2] {
        let [a] = bounds(PINNED, ["a"], rounds);
        assert_eq!((a.x, a.y, a.width, a.height), (770.0, 50.0, 30.0, 10.0));
    }
}

#[test]
fn a_nested_box_fills_and_takes_percentages_of_an_automatic_height() {
    let [fill, half] = bounds(
        "<div style='position:relative'><div><div style='height:80px'></div>\
         <div id=fill style='position:absolute;top:10px;bottom:10px;width:5px'></div>\
         <div id=half style='position:absolute;top:25%;height:50%;width:5px'></div>\
         </div></div>",
        ["fill", "half"],
        1,
    );
    assert_eq!((fill.y, fill.height), (10.0, 60.0));
    assert_eq!((half.y, half.height), (20.0, 40.0));
}

#[test]
fn positioned_blocks_in_each_other_settle_every_height() {
    let [inner, outer] = bounds(
        "<div style='position:relative'><section><div style='position:relative'><section>\
         <div style='height:30px'></div>\
         <div id=inner style='position:absolute;bottom:0;height:4px;width:5px'></div>\
         </section></div><div style='height:50px'></div>\
         <div id=outer style='position:absolute;bottom:0;height:4px;width:5px'></div>\
         </section></div>",
        ["inner", "outer"],
        1,
    );
    assert_eq!((inner.y, outer.y), (26.0, 76.0));
}

/// Laying the block out again must not leave its first paint behind.
#[test]
fn a_block_laid_out_again_paints_once() {
    let page = Page::parse(
        "<div style='position:relative'><div><p>words</p>\
         <b style='position:absolute;bottom:0'>pin</b></div></div>",
        "https://example.test/",
    );
    let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    let texts = output
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Text { text, .. } => Some(text.to_string()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(texts, ["words", "pin"]);
}
