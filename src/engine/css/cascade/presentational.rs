//! Legacy HTML presentational hints applied below author declarations.

use super::super::*;

pub(super) fn apply_presentational_hints(node: &NodeRef, style: &mut ComputedStyle) {
    if node.namespace_uri() == Some("http://www.w3.org/1999/xhtml")
        && (node.attr("dir").is_some_and(|value| {
            matches!(value.to_ascii_lowercase().as_str(), "ltr" | "rtl" | "auto")
        }) || node.tag_name() == Some("bdi")
            || node.tag_name() == Some("input")
                && node
                    .attr("type")
                    .is_some_and(|value| value.eq_ignore_ascii_case("tel")))
    {
        let (rtl, _) = selector_match::element_text_environment(node);
        style.direction = if rtl { Direction::Rtl } else { Direction::Ltr };
    }
    if let Some(align) = node.attr("align") {
        style.text_align = match align.to_ascii_lowercase().as_str() {
            "center" | "middle" => TextAlign::Center,
            "right" => TextAlign::Right,
            "justify" => TextAlign::Justify,
            _ => TextAlign::Left,
        };
    }
    if node.attr("nowrap").is_some() {
        style.white_space = WhiteSpace::NoWrap;
    }
    if style.width == Length::Auto
        && let Some(width) = node
            .attr("width")
            .and_then(|value| parse_html_length(&value))
    {
        style.width = width;
    }
    if style.height == Length::Auto
        && let Some(height) = node
            .attr("height")
            .and_then(|value| parse_html_length(&value))
    {
        style.height = height;
    }
    // Image `width` and `height` attributes also map to `aspect-ratio: auto w / h`, which
    // reserves the image's box before it loads.
    // https://html.spec.whatwg.org/multipage/rendering.html#map-to-the-aspect-ratio-property-(using-dimension-rules)
    let image_like = match node.tag_name() {
        Some("img" | "video") => true,
        Some("input") => node
            .attr("type")
            .is_some_and(|kind| kind.eq_ignore_ascii_case("image")),
        _ => false,
    };
    if image_like
        && style.aspect_ratio == AspectRatio::Auto
        && let Some(Length::Px(width)) = node.attr("width").and_then(|v| parse_html_length(&v))
        && let Some(Length::Px(height)) = node.attr("height").and_then(|v| parse_html_length(&v))
        && width > 0.0
        && height > 0.0
    {
        style.aspect_ratio = AspectRatio::Ratio {
            width,
            height,
            prefer_natural: true,
        };
    }
    if let Some(color) = node.attr("color").and_then(|value| parse_color(&value)) {
        style.color = color;
    }
    if let Some(background) = node.attr("bgcolor").and_then(|value| parse_color(&value)) {
        style.background_color = background;
    }
    // HTML table attributes are presentational hints, not author declarations.
    // https://html.spec.whatwg.org/multipage/rendering.html#tables-2
    if node.tag_name() == Some("table")
        && let Some(spacing) = node
            .attr("cellspacing")
            .and_then(|v| parse_nonnegative_integer(&v))
    {
        style.border_spacing = [Length::Px(spacing), Length::Px(spacing)];
    }
    if matches!(node.tag_name(), Some("td" | "th"))
        && let Some(table) = std::iter::successors(node.parent(), |parent| parent.parent())
            .find(|parent| parent.tag_name() == Some("table"))
        && let Some(padding) = table
            .attr("cellpadding")
            .and_then(|v| parse_nonnegative_integer(&v))
    {
        style.padding = uniform_edges(Length::Px(padding));
    }
    if node.tag_name() == Some("font") {
        if let Some(face) = node
            .attr("face")
            .and_then(|face| font_family::specified(&face))
        {
            style.font_family = face.into();
        }
        if let Some(size) = node
            .attr("size")
            .and_then(|value| value.parse::<i32>().ok())
        {
            const LEGACY_SIZES: [f32; 7] = [10.0, 13.0, 16.0, 18.0, 24.0, 32.0, 48.0];
            style.font_size = LEGACY_SIZES[(size.clamp(1, 7) - 1) as usize];
        }
    }
}

fn parse_nonnegative_integer(value: &str) -> Option<f32> {
    let value = value.trim_start_matches(['\t', '\n', '\u{c}', '\r', ' ']);
    let value = value.strip_prefix('+').unwrap_or(value);
    let digits = value
        .bytes()
        .take_while(u8::is_ascii_digit)
        .collect::<Vec<_>>();
    if digits.is_empty() {
        return None;
    }
    let integer = digits.into_iter().fold(0_u32, |value, digit| {
        value
            .saturating_mul(10)
            .saturating_add((digit - b'0') as u32)
    });
    Some(integer as f32)
}

fn parse_html_length(value: &str) -> Option<Length> {
    let value = value.trim();
    if let Some(percent) = value.strip_suffix('%') {
        percent.parse::<f32>().ok().map(Length::Percent)
    } else {
        value
            .trim_end_matches("px")
            .parse::<f32>()
            .ok()
            .map(Length::Px)
    }
}
