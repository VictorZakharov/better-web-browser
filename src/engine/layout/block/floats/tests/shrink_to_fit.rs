//! Boxes that shrink to fit floats keep the ones that share a line beside each other.
use super::*;

const STYLE: &str = "<style>ul{margin:0;padding:0;list-style:none} .left{float:left} \
    li{float:left;width:40.3px;height:10px;margin-right:3px} .right li{float:right} \
    .clear li{clear:left} .flex{display:flex}</style>";

fn width(markup: &str) -> f32 {
    let (page, layout) = boxes(&format!("{STYLE}{markup}"));
    rect(&page, &layout, "box").width
}

#[test]
fn a_floated_list_is_as_wide_as_its_items_together() {
    let (page, layout) = boxes(&format!(
        "{STYLE}<ul class=left id=box><li id=a></li> <li id=b></li> <li id=c></li></ul>"
    ));
    assert!((rect(&page, &layout, "box").width - 129.9).abs() < 0.01);
    for id in ["a", "b", "c"] {
        assert_eq!(rect(&page, &layout, id).y, 0.0, "{id}");
    }
    for class in ["left right", "flex"] {
        let markup = if class == "flex" {
            "<div class=flex><ul id=box><li></li><li></li><li></li></ul></div>".to_string()
        } else {
            format!("<ul class='{class}' id=box><li></li><li></li><li></li></ul>")
        };
        assert!((width(&markup) - 129.9).abs() < 0.01, "{class}");
    }
}

#[test]
fn cleared_floats_and_blocks_start_lines_of_their_own() {
    let item = 43.3;
    let cleared = width("<ul class='left clear' id=box><li></li><li></li><li></li></ul>");
    assert!((cleared - item).abs() < 0.01, "{cleared}");
    let around = width("<div class=left id=box><li></li><p style='width:60px'></p><li></li></div>");
    assert!((around - 60.0).abs() < 0.01, "{around}");
    let beside =
        width("<div class=left id=box><li></li><p style='width:60px;overflow:hidden'></p></div>");
    assert!((beside - 60.0 - item).abs() < 0.01, "{beside}");
}

#[test]
fn text_stands_beside_the_floats_of_its_first_line() {
    let text = width("<div class=left id=box>words</div>");
    let beside = width("<div class=left id=box><li></li>words</div>");
    assert!((beside - text - 43.3).abs() < 0.01, "{beside} {text}");
    let second = width("<div class=left id=box><li></li>a<br>words words words</div>");
    let line = width("<div class=left id=box>words words words</div>");
    assert!((second - line).abs() < 0.01, "{second} {line}");
}
