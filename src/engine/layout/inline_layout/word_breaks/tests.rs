use super::*;
use crate::engine::layout::test_support::FixedMeasurer;

/// Lays out `body` in a 100 px wide block with 10 px wide characters.
fn output(body: &str) -> (Page, LayoutOutput) {
    let page = Page::parse(
        &format!(
            "<style>body{{margin:0}}main{{width:100px;font-size:20px;line-height:20px}}</style><main>{body}</main>"
        ),
        "https://example.test/",
    );
    let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    (page, output)
}

/// The painted text of each line.
fn lines(body: &str) -> Vec<String> {
    let mut lines: Vec<(f32, String)> = Vec::new();
    for item in output(body).1.items {
        let DisplayItem::Text { rect, text, .. } = item else {
            continue;
        };
        match lines.last_mut() {
            Some((y, line)) if *y == rect.y => line.push_str(&text),
            _ => lines.push((rect.y, text.to_string())),
        }
    }
    lines.into_iter().map(|(_, line)| line).collect()
}

#[test]
fn a_word_longer_than_its_line_breaks_only_where_a_property_allows_it() {
    let word = "see abcdefghijklmnopqrstuvw end";
    assert_eq!(
        lines(&format!("<p style='margin:0'>{word}</p>")),
        ["see", "abcdefghijklmnopqrstuvw", "end"]
    );
    for style in [
        "overflow-wrap:break-word",
        "word-wrap:break-word",
        "overflow-wrap:anywhere",
        "word-break:break-word",
    ] {
        assert_eq!(
            lines(&format!("<p style='margin:0;{style}'>{word}</p>")),
            ["see", "abcdefghij", "klmnopqrst", "uvw end"],
            "{style}"
        );
    }
    assert_eq!(
        lines(&format!(
            "<p style='margin:0;word-break:break-all'>{word}</p>"
        )),
        ["see abcdef", "ghijklmnop", "qrstuvw en", "d"]
    );
}

#[test]
fn a_link_with_its_own_rule_breaks_inside_a_line_of_other_text() {
    assert_eq!(
        lines("GO <a style='word-break:break-all'>https://a.test/show/1</a>"),
        ["GO https:/", "/a.test/sh", "ow/1"]
    );
    assert_eq!(
        lines("<p style='margin:0;overflow-wrap:break-word;white-space:nowrap'>nobreakinnowraptext</p>").len(),
        1
    );
}

/// Script measures a broken word line by line, at its own offsets.
#[test]
fn fragments_of_a_broken_word_keep_their_source_offsets() {
    let (page, output) = output("<b style='overflow-wrap:anywhere'>abcdefghijklm</b>");
    let bold = page.dom.elements_named("b").next().unwrap();
    let text = bold.children.borrow()[0].id();
    let fragments = &output.fragments.text[&text];
    let offsets = fragments
        .iter()
        .map(|line| {
            let first = line.clusters.first().unwrap();
            let last = line.clusters.last().unwrap();
            (first.start, last.end, first.rect.x)
        })
        .collect::<Vec<_>>();
    assert_eq!(offsets, [(0, 10, 0.0), (10, 13, 0.0)]);
}

#[test]
fn only_anywhere_breaks_make_the_minimum_width_smaller() {
    for (style, width) in [
        ("", 150.0),
        ("overflow-wrap:break-word", 150.0),
        ("overflow-wrap:anywhere", 10.0),
        ("word-break:break-word", 10.0),
        ("word-break:break-all", 10.0),
    ] {
        let (page, output) = output(&format!(
            "<div style='width:5px'><section style='float:left;{style}'>abcdefghijklmno</section></div>"
        ));
        let section = page.dom.elements_named("section").next().unwrap();
        assert_eq!(output.node_bounds[&section.id()].width, width, "{style}");
    }
}
