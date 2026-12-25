//! Boxes that show nothing of their contents still lay them out, and paint none of them.
use super::super::*;
use crate::engine::layout::test_support::FixedMeasurer;

struct Laid {
    page: Page,
    output: LayoutOutput,
}

impl Laid {
    fn new(markup: &str) -> Self {
        let page = Page::parse(
            &format!(
                "<style>body{{margin:0}}.closed{{max-height:0;overflow:hidden}}</style>{markup}"
            ),
            "https://example.com/",
        );
        let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
        Self { page, output }
    }

    fn bounds(&self, tag: &str) -> RectF {
        let node = self.page.dom.elements_named(tag).next().unwrap();
        self.output.node_bounds[&node.id()]
    }

    /// The text and colours that are painted.
    fn painted(&self) -> String {
        self.output
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::Text { text, .. } => Some(text.to_string()),
                DisplayItem::SolidRect { color, .. } => Some(format!("[{}]", color.red)),
                _ => None,
            })
            .collect()
    }
}

const PANEL: &str = "display:block;width:50px;height:30px;background:rgb(9,0,0)";

#[test]
fn text_for_screen_readers_has_boxes_and_no_paint() {
    let laid = Laid::new(&format!(
        "<div style='position:absolute;width:1px;height:1px;overflow:hidden'><b style='{PANEL}'>read</b></div><p>seen</p>"
    ));
    let panel = laid.bounds("b");
    assert_eq!((panel.width, panel.height), (50.0, 30.0));
    assert_eq!(laid.painted(), "seen");
    assert_eq!(laid.output.content_height, 600.0);
}

#[test]
fn a_closed_flex_item_keeps_its_width_and_gap() {
    for display in ["flex", "inline-flex"] {
        let laid = Laid::new(&format!(
            "<main style='display:{display};column-gap:10px'><i class=closed><b style='{PANEL}'>closed</b></i><u style='width:20px;height:20px'></u></main>"
        ));
        let item = laid.bounds("i");
        assert_eq!((item.width, item.height), (50.0, 0.0), "{display}");
        assert_eq!(laid.bounds("u").x, 60.0, "{display}");
        assert_eq!(laid.painted(), "", "{display}");
        if display == "inline-flex" {
            assert_eq!(laid.bounds("main").width, 80.0);
        }
    }
}

#[test]
fn a_closed_inline_block_takes_its_place_in_the_line() {
    let laid = Laid::new(&format!(
        "<p><i class=closed style='display:inline-block'><b style='{PANEL}'>closed</b></i><u style='display:inline-block;width:20px;height:20px'></u></p>"
    ));
    assert_eq!(laid.bounds("i").width, 50.0);
    assert_eq!(laid.bounds("u").x, 50.0);
    assert_eq!(laid.painted(), "");
}

/// `max-height` and `overflow` do not apply to inline boxes.
#[test]
fn inline_text_is_not_hidden_by_a_maximum_height() {
    let laid = Laid::new("<p><i class=closed>inline</i></p>");
    assert_eq!(laid.painted(), "inline");
}

#[test]
fn a_fixed_box_inside_a_closed_one_is_still_painted() {
    let laid = Laid::new(&format!(
        "<div class=closed><b style='position:fixed;top:5px;left:5px;{PANEL}'></b></div>"
    ));
    assert_eq!(laid.painted(), "[9]");
}
