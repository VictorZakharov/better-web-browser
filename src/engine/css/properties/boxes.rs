//! Box generation, position, size and spacing.

use super::cssom::{serialize_scroll_edges, serialize_scroll_spacing};
use super::*;

fn length_text(style: &ComputedStyle, length: &Length) -> String {
    super::cssom::lengths::serialize_computed_length(length.clone(), style.font_size)
}

fn is_length(candidate: &Candidate<'_>) -> bool {
    parse_length(candidate.value).is_some()
}

/// https://drafts.csswg.org/css-sizing-3/#min-size-properties
fn minimum_width(value: &str) -> Option<Length> {
    match value.trim().to_ascii_lowercase().as_str() {
        "min-content" => Some(Length::MinContent),
        "max-content" => Some(Length::MaxContent),
        _ => parse_length(value),
    }
}

fn is_padding(candidate: &Candidate<'_>) -> bool {
    is_length(candidate) && shorthands::padding_length(candidate.value).is_some()
}

fn is_scroll_spacing(candidate: &Candidate<'_>) -> bool {
    super::super::scroll_spacing::supports(candidate.name, candidate.value)
}

fn apply_scroll_spacing(style: &mut ComputedStyle, declared: &Declared<'_>) {
    super::super::scroll_spacing::apply(style, declared.name, declared.value);
}

/// Up to four lengths, each accepted by `edge`.
fn are_edges(value: &str, edge: fn(&str) -> Option<Length>) -> bool {
    super::super::scroll_spacing::split_components(value).is_some_and(|lengths| {
        (1..=4).contains(&lengths.len()) && lengths.iter().all(|length| edge(length).is_some())
    })
}

pub(super) const PROPERTIES: &[Property] = &[
    Property::new(&["content"])
        .apply(|style, v| {
            set(
                &mut style.generated_content,
                GeneratedContent::parse(v.value),
            )
        })
        .copy(|style, source, _| {
            style
                .generated_content
                .clone_from(&source.generated_content)
        })
        .css_text(|style, _| style.generated_content.css_text())
        .accepts(|v| GeneratedContent::parse(v.value).is_some()),
    Property::new(&["display"])
        .apply(|style, v| {
            if let Some(keyword) = values::DisplayKeyword::find(v.value) {
                style.display = keyword.display;
                style.legacy_webkit_box = keyword.legacy_webkit_box;
            }
        })
        .copy(|style, source, _| {
            style.display = source.display;
            style.legacy_webkit_box = source.legacy_webkit_box;
        })
        .css_text(|style, _| style.display.css_keyword().to_string())
        .accepts(|v| values::DisplayKeyword::find(v.value).is_some_and(|keyword| keyword.complete)),
    Property::new(&["position"])
        .apply(|style, v| {
            style.position = match v.value {
                "relative" => Position::Relative,
                "sticky" => Position::Sticky,
                "absolute" => Position::Absolute,
                "fixed" => Position::Fixed,
                _ => Position::Static,
            };
        })
        .copy(|style, source, _| style.position = source.position)
        .css_text(|style, _| {
            match style.position {
                Position::Static => "static",
                Position::Relative => "relative",
                Position::Sticky => "sticky",
                Position::Absolute => "absolute",
                Position::Fixed => "fixed",
            }
            .to_string()
        })
        .accepts(|v| {
            matches!(
                v.value,
                "static" | "relative" | "absolute" | "fixed" | "sticky"
            )
        }),
    Property::new(&["z-index"])
        .apply(apply_z_index)
        .copy(|style, source, _| {
            style.z_index = source.z_index;
            let pending = &source.scalar_calculations.z_index;
            style.scalar_calculations.z_index.clone_from(pending);
        })
        .css_text(|style, _| {
            style
                .z_index
                .map_or_else(|| "auto".to_string(), |level| level.to_string())
        })
        .accepts(|v| {
            v.value == "auto"
                || value_parser::numbers::integer(v.value).is_some()
                || value_parser::math::number_expression(v.value).is_some()
        }),
    Property::new(&["float"])
        .apply(|style, v| {
            style.float = match v.value {
                "left" => Float::Left,
                "right" => Float::Right,
                _ => Float::None,
            };
        })
        .copy(|style, source, _| style.float = source.float)
        .css_text(|style, _| {
            match style.float {
                Float::None => "none",
                Float::Left => "left",
                Float::Right => "right",
            }
            .to_string()
        })
        .accepts(|v| matches!(v.value, "none" | "left" | "right")),
    Property::new(&["clear"])
        .apply(|style, v| set(&mut style.clear, Clear::parse(v.value)))
        .copy(|style, source, _| style.clear = source.clear)
        .css_text(|style, _| style.clear.css_keyword().to_string())
        .accepts(|v| Clear::parse(v.value).is_some()),
    Property::new(&["box-sizing", "-webkit-box-sizing"])
        .apply(|style, v| {
            style.box_sizing = if v.value == "border-box" {
                BoxSizing::BorderBox
            } else {
                BoxSizing::ContentBox
            }
        })
        .copy(|style, source, _| style.box_sizing = source.box_sizing)
        .accepts(|v| matches!(v.value, "content-box" | "border-box")),
    Property::new(&["overflow", "overflow-x", "overflow-y"])
        .apply(|style, v| style.apply_overflow(v.name, v.value))
        .copy(|style, source, name| style.copy_overflow(name, source))
        .css_text(|style, name| style.serialize_overflow(name))
        .css_text_for_aliases()
        .accepts(|v| {
            if v.keep_incomplete {
                values::Overflow::declaration_valid(v.name, v.value)
            } else {
                matches!(v.value, "visible" | "hidden" | "clip")
            }
        }),
    Property::new(&["contain"])
        .apply(|style, v| {
            style.contain_layout_or_paint = matches!(v.value, "content" | "strict")
                || v.value
                    .split_ascii_whitespace()
                    .any(|token| matches!(token, "layout" | "paint"));
        })
        .copy(|style, source, _| style.contain_layout_or_paint = source.contain_layout_or_paint),
    Property::new(&["aspect-ratio"])
        .apply(apply_aspect_ratio)
        .copy(|style, source, _| {
            style.aspect_ratio = source.aspect_ratio;
            let pending = &source.scalar_calculations.ratio;
            style.scalar_calculations.ratio.clone_from(pending);
        })
        .css_text(|style, _| style.aspect_ratio.css_text())
        .accepts(|v| values::scalars::RatioValue::parse(v.value).is_some()),
    Property::new(&["zoom"])
        .apply(|style, v| {
            if let Some(value) = values::zoom::parse(v.value) {
                value.assign(&mut style.zoom, &mut style.scalar_calculations.zoom);
            }
        })
        .copy(|style, source, _| {
            style.zoom = source.zoom;
            let pending = &source.scalar_calculations.zoom;
            style.scalar_calculations.zoom.clone_from(pending);
        })
        .css_text(|style, _| style.zoom.to_string())
        .accepts(|v| values::zoom::parse(v.value).is_some()),
    Property::new(&["object-fit"])
        .apply(|style, v| set(&mut style.object_fit, ObjectFit::parse(v.value)))
        .copy(|style, source, _| style.object_fit = source.object_fit)
        .css_text(|style, _| style.object_fit.css_text().to_string())
        .accepts(|v| ObjectFit::parse(v.value).is_some()),
    Property::new(&["object-position"])
        .apply(|style, v| set(&mut style.object_position, ObjectPosition::parse(v.value)))
        .copy(|style, source, _| style.object_position = source.object_position.clone())
        .css_text(|style, _| style.object_position.clone().css_text(style.font_size))
        .accepts(|v| ObjectPosition::parse(v.value).is_some()),
    Property::new(&["width"])
        .apply(|style, v| assign_length(&mut style.width, v.value))
        .copy(|style, source, _| style.width = source.width.clone())
        .css_text(|style, _| length_text(style, &style.width))
        .accepts(is_length),
    Property::new(&["height"])
        .apply(|style, v| assign_length(&mut style.height, v.value))
        .copy(|style, source, _| style.height = source.height.clone())
        .css_text(|style, _| length_text(style, &style.height))
        .accepts(is_length),
    Property::new(&["min-width"])
        .apply(|style, v| {
            if let Some(width) = minimum_width(v.value) {
                style.min_width = width;
            }
        })
        .copy(|style, source, _| style.min_width = source.min_width.clone())
        .accepts(|candidate| minimum_width(candidate.value).is_some()),
    Property::new(&["max-width"])
        .apply(|style, v| assign_length(&mut style.max_width, v.value))
        .copy(|style, source, _| style.max_width = source.max_width.clone())
        .accepts(is_length),
    Property::new(&["min-height"])
        .apply(|style, v| assign_length(&mut style.min_height, v.value))
        .copy(|style, source, _| style.min_height = source.min_height.clone())
        .accepts(is_length),
    Property::new(&["max-height"])
        .apply(|style, v| assign_length(&mut style.max_height, v.value))
        .copy(|style, source, _| style.max_height = source.max_height.clone())
        .accepts(is_length),
    Property::new(&["top"])
        .apply(|style, v| assign_length(&mut style.top, v.value))
        .copy(|style, source, _| style.top = source.top.clone())
        .css_text(|style, _| length_text(style, &style.top))
        .accepts(is_length),
    Property::new(&["right"])
        .apply(|style, v| assign_length(&mut style.right, v.value))
        .copy(|style, source, _| style.right = source.right.clone())
        .css_text(|style, _| length_text(style, &style.right))
        .accepts(is_length),
    Property::new(&["bottom"])
        .apply(|style, v| assign_length(&mut style.bottom, v.value))
        .copy(|style, source, _| style.bottom = source.bottom.clone())
        .css_text(|style, _| length_text(style, &style.bottom))
        .accepts(is_length),
    Property::new(&["left"])
        .apply(|style, v| assign_length(&mut style.left, v.value))
        .copy(|style, source, _| style.left = source.left.clone())
        .css_text(|style, _| length_text(style, &style.left))
        .accepts(is_length),
    Property::new(&["inset"])
        .apply(|style, v| {
            let mut inset = Edges {
                top: style.top.clone(),
                right: style.right.clone(),
                bottom: style.bottom.clone(),
                left: style.left.clone(),
            };
            assign_edges(&mut inset, v.value);
            style.top = inset.top;
            style.right = inset.right;
            style.bottom = inset.bottom;
            style.left = inset.left;
        })
        .copy(|style, source, _| {
            style.top = source.top.clone();
            style.right = source.right.clone();
            style.bottom = source.bottom.clone();
            style.left = source.left.clone();
        })
        .accepts(is_length),
    Property::new(&["margin"])
        .apply(|style, v| assign_edges(&mut style.margin, v.value))
        .copy(|style, source, _| style.margin = source.margin.clone())
        .accepts(|v| are_edges(v.value, parse_length)),
    Property::new(&["margin-top"])
        .apply(|style, v| assign_length(&mut style.margin.top, v.value))
        .copy(|style, source, _| style.margin.top = source.margin.top.clone())
        .css_text(|style, _| length_text(style, &style.margin.top))
        .accepts(is_length),
    Property::new(&["margin-right"])
        .apply(|style, v| assign_length(&mut style.margin.right, v.value))
        .copy(|style, source, _| style.margin.right = source.margin.right.clone())
        .css_text(|style, _| length_text(style, &style.margin.right))
        .accepts(is_length),
    Property::new(&["margin-bottom"])
        .apply(|style, v| assign_length(&mut style.margin.bottom, v.value))
        .copy(|style, source, _| style.margin.bottom = source.margin.bottom.clone())
        .css_text(|style, _| length_text(style, &style.margin.bottom))
        .accepts(is_length),
    Property::new(&["margin-left"])
        .apply(|style, v| assign_length(&mut style.margin.left, v.value))
        .copy(|style, source, _| style.margin.left = source.margin.left.clone())
        .css_text(|style, _| length_text(style, &style.margin.left))
        .accepts(is_length),
    Property::new(&["padding"])
        .apply(|style, v| assign_padding_edges(&mut style.padding, v.value))
        .copy(|style, source, _| style.padding = source.padding.clone())
        .accepts(|v| are_edges(v.value, shorthands::padding_length)),
    Property::new(&["padding-top"])
        .apply(|style, v| assign_padding(&mut style.padding.top, v.value))
        .copy(|style, source, _| style.padding.top = source.padding.top.clone())
        .css_text(|style, _| length_text(style, &style.padding.top))
        .accepts(is_padding),
    Property::new(&["padding-right"])
        .apply(|style, v| assign_padding(&mut style.padding.right, v.value))
        .copy(|style, source, _| style.padding.right = source.padding.right.clone())
        .css_text(|style, _| length_text(style, &style.padding.right))
        .accepts(is_padding),
    Property::new(&["padding-bottom"])
        .apply(|style, v| assign_padding(&mut style.padding.bottom, v.value))
        .copy(|style, source, _| style.padding.bottom = source.padding.bottom.clone())
        .css_text(|style, _| length_text(style, &style.padding.bottom))
        .accepts(is_padding),
    Property::new(&["padding-left"])
        .apply(|style, v| assign_padding(&mut style.padding.left, v.value))
        .copy(|style, source, _| style.padding.left = source.padding.left.clone())
        .css_text(|style, _| length_text(style, &style.padding.left))
        .accepts(is_padding),
    Property::new(&["scroll-margin"])
        .apply(apply_scroll_spacing)
        .copy(|style, source, _| style.scroll_margin = source.scroll_margin.clone())
        .css_text(|style, _| serialize_scroll_edges(style.scroll_margin.clone(), style.font_size))
        .accepts(is_scroll_spacing),
    Property::new(&["scroll-margin-top"])
        .apply(apply_scroll_spacing)
        .copy(|style, source, _| style.scroll_margin.top = source.scroll_margin.top.clone())
        .css_text(|style, _| {
            serialize_scroll_spacing(style.scroll_margin.top.clone(), style.font_size)
        })
        .accepts(is_scroll_spacing),
    Property::new(&["scroll-margin-right"])
        .apply(apply_scroll_spacing)
        .copy(|style, source, _| style.scroll_margin.right = source.scroll_margin.right.clone())
        .css_text(|style, _| {
            serialize_scroll_spacing(style.scroll_margin.right.clone(), style.font_size)
        })
        .accepts(is_scroll_spacing),
    Property::new(&["scroll-margin-bottom"])
        .apply(apply_scroll_spacing)
        .copy(|style, source, _| style.scroll_margin.bottom = source.scroll_margin.bottom.clone())
        .css_text(|style, _| {
            serialize_scroll_spacing(style.scroll_margin.bottom.clone(), style.font_size)
        })
        .accepts(is_scroll_spacing),
    Property::new(&["scroll-margin-left"])
        .apply(apply_scroll_spacing)
        .copy(|style, source, _| style.scroll_margin.left = source.scroll_margin.left.clone())
        .css_text(|style, _| {
            serialize_scroll_spacing(style.scroll_margin.left.clone(), style.font_size)
        })
        .accepts(is_scroll_spacing),
    Property::new(&["scroll-padding"])
        .apply(apply_scroll_spacing)
        .copy(|style, source, _| style.scroll_padding = source.scroll_padding.clone())
        .css_text(|style, _| serialize_scroll_edges(style.scroll_padding.clone(), style.font_size))
        .accepts(is_scroll_spacing),
    Property::new(&["scroll-padding-top"])
        .apply(apply_scroll_spacing)
        .copy(|style, source, _| style.scroll_padding.top = source.scroll_padding.top.clone())
        .css_text(|style, _| {
            serialize_scroll_spacing(style.scroll_padding.top.clone(), style.font_size)
        })
        .accepts(is_scroll_spacing),
    Property::new(&["scroll-padding-right"])
        .apply(apply_scroll_spacing)
        .copy(|style, source, _| style.scroll_padding.right = source.scroll_padding.right.clone())
        .css_text(|style, _| {
            serialize_scroll_spacing(style.scroll_padding.right.clone(), style.font_size)
        })
        .accepts(is_scroll_spacing),
    Property::new(&["scroll-padding-bottom"])
        .apply(apply_scroll_spacing)
        .copy(|style, source, _| style.scroll_padding.bottom = source.scroll_padding.bottom.clone())
        .css_text(|style, _| {
            serialize_scroll_spacing(style.scroll_padding.bottom.clone(), style.font_size)
        })
        .accepts(is_scroll_spacing),
    Property::new(&["scroll-padding-left"])
        .apply(apply_scroll_spacing)
        .copy(|style, source, _| style.scroll_padding.left = source.scroll_padding.left.clone())
        .css_text(|style, _| {
            serialize_scroll_spacing(style.scroll_padding.left.clone(), style.font_size)
        })
        .accepts(is_scroll_spacing),
];

fn apply_z_index(style: &mut ComputedStyle, declared: &Declared<'_>) {
    let pending = &mut style.scalar_calculations.z_index;
    if declared.value.eq_ignore_ascii_case("auto") {
        style.z_index = None;
        *pending = None;
    } else if let Some(level) = value_parser::numbers::integer(declared.value) {
        style.z_index = Some(level);
        *pending = None;
    } else if let Some(expression) = value_parser::math::number_expression(declared.value) {
        *pending = Some(expression);
    }
}

fn apply_aspect_ratio(style: &mut ComputedStyle, declared: &Declared<'_>) {
    let Some(ratio) = values::scalars::RatioValue::parse(declared.value) else {
        return;
    };
    if let Some(fixed) = ratio.context_free() {
        style.aspect_ratio = fixed;
        style.scalar_calculations.ratio = None;
    } else {
        style.scalar_calculations.ratio = Some(ratio);
    }
}
