use super::*;
use crate::engine::Page;

#[test]
fn word_break_properties_parse_inherit_and_answer_supports() {
    let page = Page::parse(
        "<style>main{word-break:break-all;word-wrap:break-word}b{word-break:sideways}</style><main><b></b></main>",
        "https://example.test/",
    );
    let bold = page.dom.elements_named("b").next().unwrap();
    let styles = page.style(800.0);
    assert_eq!(styles.get(&bold).word_break, WordBreak::BreakAll);
    assert_eq!(styles.get(&bold).overflow_wrap, OverflowWrap::BreakWord);
    for (condition, expected) in [
        ("word-break: keep-all", true),
        ("word-break: break-word", true),
        ("overflow-wrap: anywhere", true),
        ("word-wrap: break-word", true),
        ("overflow-wrap: break-all", false),
    ] {
        assert_eq!(
            supports::supports_matches(&format!("@supports ({condition})")),
            expected,
            "{condition}"
        );
    }
}
