use super::super::*;
use crate::engine::layout::test_support::FixedMeasurer;

fn laid(markup: &str) -> (Page, LayoutOutput) {
    let page = Page::parse(
        &format!("<style>body{{margin:0}} svg{{display:block}} p{{margin:0}}</style>{markup}"),
        "https://example.test/",
    );
    let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    (page, output)
}

fn bounds((page, output): &(Page, LayoutOutput), id: &str) -> Option<RectF> {
    let node = Node::descendants(&page.dom.document)
        .find(|node| node.attr("id").as_deref() == Some(id))
        .unwrap();
    output.node_bounds.get(&node.id()).copied()
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> Option<RectF> {
    Some(RectF {
        x,
        y,
        width,
        height,
    })
}

const BOX: &str = "<foreignObject id=f x=10 y=20 width=50 height=40><div id=d style='height:50%'>\
    </div><p id=p style='position:absolute;right:0;bottom:0;width:5px;height:5px'></p></foreignObject>";

#[test]
fn contents_are_laid_out_in_the_drawings_user_space() {
    let plain = laid(&format!("<svg width=200 height=100>{BOX}</svg>"));
    assert_eq!(bounds(&plain, "f"), rect(10.0, 20.0, 50.0, 40.0));
    assert_eq!(bounds(&plain, "d"), rect(10.0, 20.0, 50.0, 20.0));
    assert_eq!(bounds(&plain, "p"), rect(55.0, 55.0, 5.0, 5.0));

    let scaled = laid(&format!(
        "<svg width=200 height=100 viewBox='0 0 100 50'><g transform='translate(5 5)'>{BOX}</g></svg>"
    ));
    assert_eq!(bounds(&scaled, "f"), rect(30.0, 50.0, 100.0, 80.0));
    assert_eq!(bounds(&scaled, "d"), rect(30.0, 50.0, 100.0, 40.0));

    let centered = laid(&format!(
        "<svg width=200 height=100 viewBox='0 0 100 100'>{BOX}</svg>"
    ));
    assert_eq!(bounds(&centered, "f"), rect(60.0, 20.0, 50.0, 40.0));
}

#[test]
fn inline_and_nested_drawings_place_their_foreign_objects() {
    let inline = laid(&format!(
        "<div style='padding-left:7px'><svg style='display:inline' width=200 height=100>\
         <svg x=10 y=10 width=100 height=50 viewBox='0 0 200 100'>{BOX}</svg></svg></div>"
    ));
    assert_eq!(bounds(&inline, "f"), rect(22.0, 20.0, 25.0, 20.0));
}

#[test]
fn a_switch_shows_its_foreign_object_or_its_first_alternative() {
    let first = laid(&format!(
        "<svg width=200 height=100><switch>{BOX}<text>no</text></switch></svg>"
    ));
    assert!(bounds(&first, "d").is_some());
    let second = laid(&format!(
        "<svg width=200 height=100><switch><g></g>{BOX}</switch><defs>{BOX}</defs></svg>"
    ));
    assert_eq!(bounds(&second, "d"), None);
}

#[test]
fn text_paints_over_the_drawing_and_is_clipped_to_the_object() {
    let (_, output) = laid(
        "<svg width=200 height=100><foreignObject width=50 height=40>\
         <p>label</p></foreignObject><rect width=200 height=100 /></svg>",
    );
    let image = output
        .items
        .iter()
        .position(|item| matches!(item, DisplayItem::Image { .. }))
        .unwrap();
    let text = output
        .items
        .iter()
        .position(|item| matches!(item, DisplayItem::Text { text, .. } if text.contains("label")));
    assert!(text.unwrap() > image);
    assert!(
        output.items[image..text.unwrap()]
            .iter()
            .any(|item| format!("{item:?}").contains("Clip"))
    );
}

#[test]
fn geometry_follows_attributes_and_author_styles() {
    let styled = laid(
        "<style>#f{width:30px}</style><svg width=200 height=100>\
         <foreignObject id=f x='10%' width=50 height=40></foreignObject></svg>",
    );
    assert_eq!(bounds(&styled, "f"), rect(20.0, 0.0, 30.0, 40.0));
}
