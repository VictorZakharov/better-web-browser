//! Preferred aspect-ratio transfers for boxes with one automatic dimension.

use super::*;

/// Whether an unloaded image's placeholder size may stand in for its natural size. It may not
/// when an `aspect-ratio` is specified, such as the `auto w / h` that HTML `width` and `height`
/// attributes map to: that ratio exists to reserve the image's box before it loads.
/// https://html.spec.whatwg.org/multipage/rendering.html#map-to-the-aspect-ratio-property-(using-dimension-rules)
pub(super) fn uses_placeholder_ratio(style: &ComputedStyle, unloaded: bool) -> bool {
    !unloaded || style.aspect_ratio == AspectRatio::Auto
}

pub(super) fn height_from_width(
    style: &ComputedStyle,
    natural: Option<(f32, f32)>,
    content_width: f32,
    horizontal_insets: f32,
    vertical_insets: f32,
) -> Option<f32> {
    let (ratio, specified_ratio) = style.aspect_ratio.preferred(natural)?;
    let border_box = specified_ratio && style.box_sizing == BoxSizing::BorderBox;
    let width = content_width + if border_box { horizontal_insets } else { 0.0 };
    let height = width / ratio - if border_box { vertical_insets } else { 0.0 };
    height.is_finite().then_some(height.max(0.0))
}

pub(super) fn width_from_height(
    style: &ComputedStyle,
    natural: Option<(f32, f32)>,
    content_height: f32,
    horizontal_insets: f32,
    vertical_insets: f32,
) -> Option<f32> {
    let (ratio, specified_ratio) = style.aspect_ratio.preferred(natural)?;
    let border_box = specified_ratio && style.box_sizing == BoxSizing::BorderBox;
    let height = content_height + if border_box { vertical_insets } else { 0.0 };
    let width = height * ratio - if border_box { horizontal_insets } else { 0.0 };
    width.is_finite().then_some(width.max(0.0))
}

/// The border-box width an automatic width takes from a definite height through the box's
/// `aspect-ratio`, before its own width constraints.
/// https://drafts.csswg.org/css-sizing-4/#aspect-ratio-automatic
pub(super) fn automatic_outer_width(
    style: &ComputedStyle,
    percentage_height_basis: Option<f32>,
    viewport: &LayoutViewport,
    horizontal_insets: f32,
    vertical_insets: f32,
) -> Option<f32> {
    if style.width != Length::Auto || style.height == Length::Auto {
        return None;
    }
    style.aspect_ratio.preferred(None)?;
    let resolve = |length: &Length| {
        resolve_content_height(
            length.clone(),
            percentage_height_basis,
            viewport,
            style.font_size,
            vertical_insets,
            style.box_sizing,
        )
    };
    let mut height = resolve(&style.height)?;
    if let Some(maximum) = resolve(&style.max_height) {
        height = height.min(maximum);
    }
    height = height.max(resolve(&style.min_height).unwrap_or(0.0));
    width_from_height(style, None, height, horizontal_insets, vertical_insets)
        .map(|width| width + horizontal_insets)
}

pub(super) fn automatic_block_height(
    style: &ComputedStyle,
    content_width: f32,
    horizontal_insets: f32,
    vertical_insets: f32,
    natural_content_height: f32,
) -> f32 {
    let Some(ratio_height) = height_from_width(
        style,
        None,
        content_width,
        horizontal_insets,
        vertical_insets,
    ) else {
        return natural_content_height;
    };
    // CSS Sizing 4 §4.3: a non-scroll-container retains its content-based
    // automatic minimum in the ratio-dependent axis. Scroll containers can
    // keep the ratio and expose overflow instead.
    let scroll_container = matches!(
        style.overflow_axes().1,
        Overflow::Auto | Overflow::Scroll | Overflow::Hidden
    );
    if scroll_container {
        ratio_height
    } else {
        natural_content_height.max(ratio_height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn border_box_ratio_transfers_insets_but_auto_natural_ratio_does_not() {
        let mut style = ComputedStyle::initial();
        style.aspect_ratio = AspectRatio::parse("2 / 1").unwrap();
        style.box_sizing = BoxSizing::BorderBox;
        assert_eq!(
            height_from_width(&style, None, 180.0, 20.0, 10.0),
            Some(90.0)
        );
        assert_eq!(
            width_from_height(&style, None, 90.0, 20.0, 10.0),
            Some(180.0)
        );
        style.aspect_ratio = AspectRatio::Auto;
        assert_eq!(
            height_from_width(&style, Some((200.0, 100.0)), 180.0, 20.0, 10.0),
            Some(90.0)
        );
    }

    #[test]
    fn a_definite_height_sets_the_width_of_blocks_flex_items_and_grid_items() {
        let page = Page::parse(
            "<style>body{margin:0}a,b,i,u{aspect-ratio:2;height:40px;flex:none}b{display:block;\
             padding:10px;box-sizing:border-box}main{display:flex;width:500px}\
             section{display:grid;width:500px;height:100px}i{height:50%;min-height:60px}\
             u{position:absolute}</style>\
             <main><a></a></main><b></b><section><i></i></section><u></u>",
            "https://example.test/",
        );
        let output = layout_page(
            &page,
            800.0,
            600.0,
            &mut crate::engine::layout::test_support::FixedMeasurer,
        );
        let size = |tag| {
            let node = page.dom.elements_named(tag).next().unwrap();
            let bounds = output.node_bounds[&node.id()];
            (bounds.width, bounds.height)
        };
        assert_eq!(size("a"), (80.0, 40.0));
        assert_eq!(size("b"), (80.0, 40.0));
        assert_eq!(size("i"), (120.0, 60.0));
        assert_eq!(size("u"), (80.0, 40.0));
    }

    #[test]
    fn preferred_ratio_respects_content_minimum_except_for_scroll_containers() {
        let mut style = ComputedStyle::initial();
        style.aspect_ratio = AspectRatio::parse("1 / 1").unwrap();
        assert_eq!(
            automatic_block_height(&style, 100.0, 0.0, 0.0, 130.0),
            130.0
        );
        style.apply_overflow("overflow", "auto");
        assert_eq!(
            automatic_block_height(&style, 100.0, 0.0, 0.0, 130.0),
            100.0
        );
    }
}
