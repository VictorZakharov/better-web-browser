//! Border widths, colors, radius and the table border model.

use super::cssom::serialize_color;
use super::values::{border_widths, borders};
use super::*;

/// Border styles are not kept: the engine draws every visible border as a solid line.
fn is_border(candidate: &Candidate<'_>) -> bool {
    borders::shorthand_valid(candidate.value, candidate.keep_incomplete)
}

fn is_width(candidate: &Candidate<'_>) -> bool {
    border_widths::parse(candidate.value).is_some()
}

fn width_text(style: &ComputedStyle, width: &Length) -> String {
    super::cssom::lengths::serialize_computed_length(width.clone(), style.font_size)
}

fn apply_width(style: &mut ComputedStyle, declared: &Declared<'_>) {
    border_widths::apply(style, declared.name, declared.value);
}

fn apply_border(style: &mut ComputedStyle, declared: &Declared<'_>) {
    style.apply_border_shorthand(declared.name, declared.value);
}

fn apply_color(style: &mut ComputedStyle, declared: &Declared<'_>) {
    style.apply_border_color(declared.name, declared.value);
}

fn copy_side_color(style: &mut ComputedStyle, source: &ComputedStyle, name: &str) {
    if let Some(side) = borders::color_side(name) {
        style.border_colors[side] = source.border_colors[side];
    }
}

pub(super) const PROPERTIES: &[Property] = &[
    Property::new(&["border"])
        .apply(apply_border)
        .copy(|style, source, _| {
            style.border_width = source.border_width.clone();
            style.border_colors = source.border_colors;
        })
        .accepts(is_border),
    Property::new(&["border-top"])
        .apply(apply_border)
        .copy(|style, source, name| {
            style.border_width.top = source.border_width.top.clone();
            copy_side_color(style, source, name);
        })
        .accepts(is_border),
    Property::new(&["border-right"])
        .apply(apply_border)
        .copy(|style, source, name| {
            style.border_width.right = source.border_width.right.clone();
            copy_side_color(style, source, name);
        })
        .accepts(is_border),
    Property::new(&["border-bottom"])
        .apply(apply_border)
        .copy(|style, source, name| {
            style.border_width.bottom = source.border_width.bottom.clone();
            copy_side_color(style, source, name);
        })
        .accepts(is_border),
    Property::new(&["border-left"])
        .apply(apply_border)
        .copy(|style, source, name| {
            style.border_width.left = source.border_width.left.clone();
            copy_side_color(style, source, name);
        })
        .accepts(is_border),
    Property::new(&["border-width"])
        .apply(apply_width)
        .copy(|style, source, _| style.border_width = source.border_width.clone())
        .accepts(|v| border_widths::edges(v.value).is_some()),
    Property::new(&["border-top-width"])
        .apply(apply_width)
        .copy(|style, source, _| style.border_width.top = source.border_width.top.clone())
        .css_text(|style, _| width_text(style, &style.border_width.top))
        .accepts(is_width),
    Property::new(&["border-right-width"])
        .apply(apply_width)
        .copy(|style, source, _| style.border_width.right = source.border_width.right.clone())
        .css_text(|style, _| width_text(style, &style.border_width.right))
        .accepts(is_width),
    Property::new(&["border-bottom-width"])
        .apply(apply_width)
        .copy(|style, source, _| style.border_width.bottom = source.border_width.bottom.clone())
        .css_text(|style, _| width_text(style, &style.border_width.bottom))
        .accepts(is_width),
    Property::new(&["border-left-width"])
        .apply(apply_width)
        .copy(|style, source, _| style.border_width.left = source.border_width.left.clone())
        .css_text(|style, _| width_text(style, &style.border_width.left))
        .accepts(is_width),
    Property::new(&["border-color"])
        .apply(apply_color)
        .copy(|style, source, _| style.border_colors = source.border_colors)
        .css_text(|style, _| colors_text(&style.resolved_border_colors()))
        .accepts(|v| borders::color_values(v.value).is_some()),
    Property::new(&[
        "border-top-color",
        "border-right-color",
        "border-bottom-color",
        "border-left-color",
    ])
    .apply(apply_color)
    .copy(copy_side_color)
    .css_text(|style, name| {
        let side = borders::color_side(name).unwrap_or(0);
        serialize_color(style.resolved_border_colors()[side])
    })
    .css_text_for_aliases()
    .accepts(|v| borders::color_values(v.value).is_some_and(|colors| colors.len() == 1)),
    Property::new(&["border-radius"])
        .apply(|style, v| {
            let first = v.value.split('/').next();
            let first = first.and_then(|value| value.split_ascii_whitespace().next());
            set(&mut style.border_radius, first.and_then(parse_length));
        })
        .copy(|style, source, _| style.border_radius = source.border_radius.clone())
        .css_text(|style, _| width_text(style, &style.border_radius))
        .accepts(|v| parse_length(v.value).is_some()),
    Property::new(&["border-collapse"])
        .inherited()
        .apply(|style, v| style.border_collapse = v.value == "collapse")
        .copy(|style, source, _| style.border_collapse = source.border_collapse)
        .css_text(|style, _| {
            if style.border_collapse {
                "collapse".into()
            } else {
                "separate".into()
            }
        })
        .accepts(|v| matches!(v.value, "separate" | "collapse")),
    Property::new(&["table-layout"])
        .apply(|style, v| style.table_layout_fixed = v.value == "fixed")
        .copy(|style, source, _| style.table_layout_fixed = source.table_layout_fixed)
        .css_text(|style, _| {
            if style.table_layout_fixed {
                "fixed".into()
            } else {
                "auto".into()
            }
        })
        .accepts(|v| matches!(v.value, "auto" | "fixed")),
    Property::new(&["border-spacing"])
        .inherited()
        .apply(|style, v| set(&mut style.border_spacing, table_spacing::parse(v.value)))
        .copy(|style, source, _| style.border_spacing = source.border_spacing.clone())
        .css_text(|style, _| {
            let (horizontal, vertical) = table_spacing::computed(style);
            format!(
                "{} {}",
                super::cssom::serialize_px(horizontal),
                super::cssom::serialize_px(vertical)
            )
        })
        .accepts(|v| table_spacing::parse(v.value).is_some()),
    Property::new(&["caption-side"])
        .inherited()
        .apply(|style, v| style.caption_side_bottom = v.value == "bottom")
        .copy(|style, source, _| style.caption_side_bottom = source.caption_side_bottom)
        .css_text(|style, _| {
            if style.caption_side_bottom {
                "bottom".into()
            } else {
                "top".into()
            }
        })
        .accepts(|v| matches!(v.value, "top" | "bottom")),
];

/// The shortest of the one- to four-value forms, in top, right, bottom, left order.
fn colors_text(colors: &[Color; 4]) -> String {
    let count = if colors[1] != colors[3] {
        4
    } else if colors[0] != colors[2] {
        3
    } else if colors[0] != colors[1] {
        2
    } else {
        1
    };
    let colors = colors[..count].iter().map(|color| serialize_color(*color));
    colors.collect::<Vec<_>>().join(" ")
}
