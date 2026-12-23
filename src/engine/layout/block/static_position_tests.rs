use super::super::super::*;
use crate::engine::layout::test_support::FixedMeasurer;

/// Position of a 10x20 absolutely positioned `#a` in a 100x60 container at the page origin.
fn position(container: &str, child: &str) -> (f32, f32) {
    let page = Page::parse(
        &format!(
            "<style>body{{margin:0}}#c{{position:relative;width:100px;height:60px;{container}}}\
             #a{{position:absolute;width:10px;height:20px;{child}}}</style>\
             <div id=c><b>x</b><i id=a></i></div>"
        ),
        "https://example.test/",
    );
    let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    let node = Node::descendants(&page.dom.document)
        .find(|node| node.attr("id").as_deref() == Some("a"))
        .unwrap();
    let bounds = output.node_bounds[&node.id()];
    (bounds.x, bounds.y)
}

#[test]
fn grid_children_align_in_the_content_box_on_axes_without_insets() {
    let centered = "display:grid;align-items:center;justify-items:center";
    assert_eq!(position(centered, ""), (45.0, 20.0));
    assert_eq!(position(centered, "left:-2px"), (-2.0, 20.0));
    assert_eq!(position(centered, "bottom:0"), (45.0, 40.0));
    assert_eq!(
        position(centered, "align-self:end;justify-self:end"),
        (90.0, 40.0)
    );
    assert_eq!(position("display:grid", ""), (0.0, 0.0));
}

#[test]
fn margins_belong_to_the_aligned_box() {
    let centered = "display:grid;align-items:center;justify-items:center";
    assert_eq!(position(centered, "margin:10px 0 0 10px"), (50.0, 25.0));
}

#[test]
fn flex_children_are_placed_as_the_only_item() {
    let end = "display:flex;justify-content:flex-end;align-items:center";
    assert_eq!(position(end, ""), (90.0, 20.0));
    assert_eq!(
        position(&format!("{end};flex-direction:column"), ""),
        (45.0, 40.0)
    );
    assert_eq!(
        position("display:flex;flex-direction:row-reverse", ""),
        (90.0, 0.0)
    );
    assert_eq!(
        position("display:flex;justify-content:space-between", ""),
        (0.0, 0.0)
    );
    assert_eq!(
        position("display:flex;justify-content:space-around", ""),
        (45.0, 0.0)
    );
}

#[test]
fn block_containers_keep_the_content_start() {
    assert_eq!(position("align-items:center", "top:0"), (0.0, 0.0));
}

#[test]
fn generated_boxes_align_too() {
    let page = Page::parse(
        "<style>body{margin:0}#c{position:relative;display:grid;align-items:center;height:60px}\
         #c::before{content:'';position:absolute;left:0;width:10px;height:20px;background:red}\
         </style><div id=c></div>",
        "https://example.test/",
    );
    let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    let painted = output.items.iter().find_map(|item| match item {
        DisplayItem::SolidRect { rect, color, .. } if color.red == 255 && color.green == 0 => {
            Some(*rect)
        }
        _ => None,
    });
    assert_eq!(painted.map(|rect| rect.y), Some(20.0));
}
