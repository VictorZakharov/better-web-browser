use super::*;

fn computed(css: &str) -> ComputedStyle {
    let dom = crate::engine::dom::parse(&format!(
        "<style>{css}</style><main><button>text</button></main>"
    ));
    let styles = StyleSet::from_dom(&dom, &[], 800.0);
    let button = dom.elements_named("button").next().unwrap();
    styles.get(&button).clone()
}

fn widths(css: &str) -> [f32; 4] {
    let width = computed(css).border_width;
    [width.top, width.right, width.bottom, width.left].map(|side| side.resolve(0.0, 16.0).unwrap())
}

#[test]
fn a_border_without_a_line_style_has_no_width() {
    assert_eq!(widths(""), [2.0; 4], "the user agent's own border");
    assert_eq!(widths("button { border-style: none }"), [0.0; 4]);
    assert_eq!(
        widths("button { border-style: hidden solid }"),
        [0.0, 2.0, 0.0, 2.0]
    );
    assert_eq!(
        widths("button { border-left-style: none }"),
        [2.0, 2.0, 2.0, 0.0]
    );
    assert_eq!(
        widths("button { border: 0 } button { border-width: 5px }"),
        [0.0; 4]
    );
}

#[test]
fn a_line_style_shows_the_declared_or_medium_width() {
    assert_eq!(
        widths("button { border: none } button { border-style: solid }"),
        [3.0; 4]
    );
    assert_eq!(
        widths("* { border-width: 0; border-style: solid } button { border-width: 1px }"),
        [1.0; 4]
    );
    assert_eq!(
        widths("button { border: 4px none } button { border-top-style: dashed }"),
        [4.0, 0.0, 0.0, 0.0]
    );
}

#[test]
fn invalid_line_styles_are_ignored() {
    for value in ["", "wavy", "solid wavy", "solid solid solid solid solid"] {
        assert_eq!(sides(value), None, "{value}");
    }
    assert_eq!(widths("button { border-style: wavy }"), [2.0; 4]);
}
