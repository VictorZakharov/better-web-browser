use super::*;
use crate::engine::DecodedImage;
use crate::engine::layout::test_support::FixedMeasurer;

fn items(source: &str) -> Vec<DisplayItem> {
    let mut page = Page::parse(
        &format!("<style>body{{margin:0}}</style>{source}"),
        "https://example.test/",
    );
    page.images.insert(
        "https://example.test/a.png".into(),
        DecodedImage {
            width: 10,
            height: 20,
            bgra: vec![255; 800].into(),
        },
    );
    layout_page(&page, 800.0, 600.0, &mut FixedMeasurer).items
}

fn image_items(items: &[DisplayItem]) -> Vec<(RectF, &str)> {
    items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Image { rect, url, .. } => Some((*rect, url.as_str())),
            _ => None,
        })
        .collect()
}

#[test]
fn color_functions_change_boxes_text_and_pictures_but_not_their_surroundings() {
    let items = items(
        "<p style='color:#fff'>outside</p><div style='filter:invert(1);background:#fff;color:#000'>\
         inside<img src=a.png></div>",
    );
    let texts: Vec<_> = items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Text { text, color, .. } => Some((text.as_ref(), color.red)),
            _ => None,
        })
        .collect();
    assert_eq!(texts, [("outside", 255), ("inside", 255)]);
    assert!(
        items
            .iter()
            .any(|item| matches!(item, DisplayItem::SolidRect { color, .. }
        if *color == Color::rgb(0, 0, 0)))
    );
    let images = image_items(&items);
    let (filter, source) = ImageFilter::parse(images[0].1).unwrap();
    assert_eq!(source, "https://example.test/a.png");
    assert_eq!(
        filter,
        ImageFilter::Color(vec![Operation::named("invert", 1.0).unwrap()])
    );
}

#[test]
fn a_drop_shadow_is_painted_below_its_picture_with_room_for_the_blur() {
    let items =
        items("<img src=a.png style='display:block;filter:drop-shadow(3px 4px 2px #10203040)'>");
    let images = image_items(&items);
    assert_eq!(images.len(), 2);
    let (picture, url) = images[1];
    assert_eq!(url, "https://example.test/a.png");
    let (shadow, key) = images[0];
    assert_eq!(
        (shadow.x, shadow.y, shadow.width, shadow.height),
        (
            3.0 - 6.0,
            4.0 - 6.0,
            picture.width + 12.0,
            picture.height + 12.0
        )
    );
    let (filter, source) = ImageFilter::parse(key).unwrap();
    assert_eq!(source, url);
    let covered = filter.source_rect(shadow);
    for (actual, expected) in [
        (covered.x, 3.0),
        (covered.y, 4.0),
        (covered.width, picture.width),
        (covered.height, picture.height),
    ] {
        assert!((actual - expected).abs() < 0.01, "{covered:?}");
    }
    let ImageFilter::Blur { shadow, .. } = filter else {
        panic!("expected a blur");
    };
    assert_eq!(
        shadow.map(|color| [color.red, color.green, color.blue, color.alpha]),
        Some([0x10, 0x20, 0x30, 0x40])
    );
}

#[test]
fn groups_without_a_single_picture_are_painted_unblurred() {
    let items = items("<div style='filter:blur(4px)'>text<img src=a.png></div>");
    assert_eq!(image_items(&items)[0].1, "https://example.test/a.png");
}

#[test]
fn an_opacity_function_groups_the_box_and_nested_filters_apply_inside_out() {
    let items = items(
        "<div style='filter:invert(1) opacity(.5)'><img src=a.png style='filter:sepia(1)'></div>",
    );
    assert!(items.iter().any(
        |item| matches!(item, DisplayItem::BeginOpacity { opacity, .. }
        if *opacity == 0.5)
    ));
    let images = image_items(&items);
    let (outer, inner_key) = ImageFilter::parse(images[0].1).unwrap();
    let (inner, _) = ImageFilter::parse(inner_key).unwrap();
    assert_eq!(
        outer,
        ImageFilter::Color(vec![Operation::named("invert", 1.0).unwrap()])
    );
    assert_eq!(
        inner,
        ImageFilter::Color(vec![Operation::named("sepia", 1.0).unwrap()])
    );
}
