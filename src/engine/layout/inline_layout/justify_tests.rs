//! `text-align: justify` widens the word gaps of soft-wrapped lines only.
use super::*;
use crate::engine::layout::test_support::FixedMeasurer;

/// Each word's x and y, with FixedMeasurer's 10px per character at 20px.
fn words(css: &str, text: &str) -> Vec<(String, f32, f32)> {
    let page = Page::parse(
        &format!(
            "<style>body{{margin:0}}main{{width:100px;font-size:20px;line-height:24px;{css}}}</style><main>{text}</main>"
        ),
        "https://example.test/",
    );
    layout_page(&page, 800.0, 600.0, &mut FixedMeasurer)
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Text { text, rect, .. } => Some((text.trim().to_string(), rect.x, rect.y)),
            _ => None,
        })
        .collect()
}

#[test]
fn soft_wrapped_lines_fill_the_line_and_the_last_line_aligns_to_start() {
    // "aa bb cc" is 80px of a 100px line: two gaps share 20px. A run's x includes its leading
    // space, so " cc" ends the line at 100px. The last line keeps its
    // natural spacing; so does the line before a forced break.
    let justified = words("text-align:justify", "aa bb cc dd ee<br>ff gg hh ii jj kk");
    let x = |word: &str| justified.iter().find(|(text, ..)| text == word).unwrap().1;
    assert_eq!(x("aa"), 0.0);
    assert_eq!(x("bb"), 30.0, "{justified:?}");
    assert_eq!(x("cc"), 70.0, "{justified:?}");
    assert_eq!(x("ee"), 20.0, "{justified:?}");
    assert_eq!(x("gg"), 30.0, "{justified:?}");
    assert_eq!(x("kk"), 50.0, "{justified:?}");
    let plain = words("", "aa bb cc dd ee");
    assert_eq!(
        plain.iter().find(|(text, ..)| text == "cc").unwrap().1,
        50.0
    );
}

#[test]
fn justify_aligns_unexpanded_lines_to_the_start_side() {
    let rtl = words("text-align:justify;direction:rtl", "aa bb");
    assert_eq!(
        rtl.first().map(|word| word.1 + 50.0),
        Some(100.0),
        "{rtl:?}"
    );
}
