use crate::engine::Page;
use crate::engine::css::Length;
use crate::engine::css::supports::{cssom_declaration_value, supports_declaration_value};

fn style_of(css: &str, markup: &str) -> crate::engine::css::ComputedStyle {
    let mut page = Page::parse(
        &format!("<style>{css}</style>{markup}"),
        "https://example.test/",
    );
    page.refresh_resources(800.0);
    let styles = page.style(800.0);
    let target = crate::engine::dom::Node::descendants(&page.dom.document)
        .find(|node| node.attr("id").as_deref() == Some("t"))
        .expect("target");
    let style: &crate::engine::css::ComputedStyle = styles.styles.get(&target.id()).expect("style");
    style.clone()
}

#[test]
fn inline_and_block_shorthands_map_to_physical_sides() {
    let style = style_of(
        "#t{margin-inline:auto 3px;padding-inline:64px;padding-block:4px 5px;inset-inline:1px 2px;inset-block-start:7px;position:relative}",
        "<div id=t></div>",
    );
    assert_eq!(style.margin.left, Length::Auto);
    assert_eq!(style.margin.right, Length::Px(3.0));
    assert_eq!(
        (style.padding.left.clone(), style.padding.right.clone()),
        (Length::Px(64.0), Length::Px(64.0))
    );
    assert_eq!(
        (style.padding.top.clone(), style.padding.bottom.clone()),
        (Length::Px(4.0), Length::Px(5.0))
    );
    assert_eq!(
        (style.left.clone(), style.right.clone(), style.top.clone()),
        (Length::Px(1.0), Length::Px(2.0), Length::Px(7.0))
    );
}

#[test]
fn inline_start_follows_the_inherited_direction() {
    let style = style_of(
        "#t{margin-inline-start:9px;padding-inline-end:4px}",
        "<div dir=rtl><p id=t></p></div>",
    );
    assert_eq!(style.margin.right, Length::Px(9.0));
    assert_eq!(style.margin.left, Length::Px(0.0));
    assert_eq!(style.padding.left, Length::Px(4.0));
}

#[test]
fn logical_sizes_and_later_physical_declarations_share_one_value() {
    let style = style_of(
        "#t{inline-size:120px;max-block-size:30px;padding-inline-start:8px;padding-left:2px}",
        "<div id=t></div>",
    );
    assert_eq!(style.width, Length::Px(120.0));
    assert_eq!(style.max_height, Length::Px(30.0));
    assert_eq!(style.padding.left, Length::Px(2.0));
}

#[test]
fn css_wide_keywords_and_feature_queries_accept_logical_properties() {
    let style = style_of(
        "div{padding-block:6px}#t{padding-block:inherit}",
        "<div><p id=t></p></div>",
    );
    assert_eq!(style.padding.top, Length::Px(6.0));
    for (property, value) in [
        ("margin-inline", "auto"),
        ("padding-block", "1px 2px"),
        ("inset-inline-end", "0"),
        ("inline-size", "50%"),
    ] {
        assert!(
            supports_declaration_value(property, value),
            "{property}: {value}"
        );
    }
    assert!(!supports_declaration_value("padding-inline", "1px 2px 3px"));
    assert!(!supports_declaration_value("padding-inline", "-1px"));
}

#[test]
fn line_names_survive_custom_property_substitution() {
    // developer.mozilla.org supplies its whole track list, line names included, through a
    // custom property. The feature query still declines named lines.
    let tracks = "[full-start] minmax(15rem,1fr) [content-start] minmax(0,48rem) [full-end]";
    assert!(cssom_declaration_value("grid-template-columns", tracks));
    assert!(!supports_declaration_value("grid-template-columns", tracks));
    let style = style_of(
        &format!("#t{{display:grid;--cols:{tracks};grid-template-columns:var(--cols)}}"),
        "<div id=t></div>",
    );
    assert_eq!(style.grid_template_columns, tracks);
}
