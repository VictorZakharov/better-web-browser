use super::*;
use crate::engine::DecodedImage;
use crate::engine::layout::test_support::FixedMeasurer;

/// The outline of every mask, and whether the image is painted inside one.
fn masks(css: &str, markup: &str) -> (Vec<Vec<[f32; 2]>>, bool) {
    let mut page = Page::parse(
        &format!("<style>body{{margin:0}}{css}</style>{markup}"),
        "https://example.test/",
    );
    page.images.insert(
        "https://example.test/a.png".into(),
        DecodedImage {
            width: 20,
            height: 20,
            bgra: vec![255; 1600].into(),
        },
    );
    let layout = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    let (mut depth, mut masked, mut outlines) = (0, false, Vec::new());
    for item in &layout.items {
        match item {
            DisplayItem::BeginCssMask { outline, .. } => {
                depth += 1;
                outlines.push(outline.clone().unwrap().points);
            }
            DisplayItem::EndMask { .. } => depth -= 1,
            DisplayItem::Image { .. } | DisplayItem::BackgroundImage { .. } => masked = depth > 0,
            _ => {}
        }
    }
    assert_eq!(depth, 0);
    (outlines, masked)
}

#[test]
fn block_inline_and_replaced_pictures_are_clipped_to_their_rounded_box() {
    for (css, markup) in [
        (
            "#a{width:40px;height:40px;border-radius:50%;background:url(a.png)}",
            "<div id=a></div>",
        ),
        (
            "#a{border-radius:8px;background:url(a.png)}",
            "<span id=a>text</span>",
        ),
        ("#a{border-radius:50%}", "<img id=a src=a.png>"),
        (
            "#a{border-radius:50%;display:block}",
            "<img id=a src=a.png>",
        ),
    ] {
        let (outlines, masked) = masks(css, markup);
        assert_eq!(outlines.len(), 1, "{css} {markup}");
        assert!(masked, "{css} {markup}");
    }
}

#[test]
fn a_circle_outline_stays_on_the_circle() {
    let (outlines, _) = masks(
        "#a{width:40px;height:40px;border-radius:50%;background:url(a.png)}",
        "<div id=a></div>",
    );
    for [x, y] in &outlines[0] {
        assert!(((x - 20.0).hypot(y - 20.0) - 20.0).abs() < 0.01);
    }
}

#[test]
fn pictures_that_clear_the_corners_need_no_mask() {
    let icon =
        "#a{width:60px;height:60px;border-radius:12px;background:url(a.png) center no-repeat}";
    assert_eq!(masks(icon, "<div id=a></div>"), (Vec::new(), false));
    let square = "#a{width:40px;height:40px;background:url(a.png)}";
    assert_eq!(masks(square, "<div id=a></div>"), (Vec::new(), false));
}

#[test]
fn padding_and_borders_consume_the_radius_of_a_picture() {
    let (outlines, _) = masks(
        "#a{border-radius:6px;padding:4px;border:2px solid red;display:block}",
        "<img id=a src=a.png>",
    );
    assert!(outlines.is_empty());
}
