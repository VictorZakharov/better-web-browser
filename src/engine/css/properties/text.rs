//! Fonts, text layout and text decoration.

use super::cssom::{serialize_color, serialize_px};
use super::values::{
    BoxOrient, LineClamp, LineHeight, TextOverflow, text_decoration, text_spacing,
};
use super::*;

/// The spellings of a decoration property differ only in name.
const fn decoration(names: &'static [&'static str]) -> Property {
    Property::new(names)
        .apply(|style, v| text_decoration::apply(style, v.name, v.value))
        .accepts(|v| text_decoration::valid(v.name, v.value))
}

fn apply_spacing(style: &mut ComputedStyle, declared: &Declared<'_>) {
    if let Some(spacing) = text_spacing::SpacingValue::parse(declared.value) {
        style.assign_spacing(declared.name, spacing);
    }
}

fn is_spacing(candidate: &Candidate<'_>) -> bool {
    supports::single_component_or_calc(candidate.value)
        && parse_text_spacing(candidate.value, 16.0).is_some()
}

pub(super) const PROPERTIES: &[Property] = &[
    Property::new(&["font-size"])
        .inherited()
        .apply(|style, v| {
            let size = parse_font_size_for_viewport(
                v.value,
                v.inherited_font_size(),
                v.viewport_width,
                v.viewport_height,
                style.root_font_size,
            );
            set(&mut style.font_size, size);
        })
        .copy(|style, source, _| style.font_size = source.font_size)
        .css_text(|style, _| serialize_px(style.font_size))
        .accepts(|v| {
            supports::single_component_or_calc(v.value) && parse_font_size(v.value, 16.0).is_some()
        }),
    Property::new(&["font-weight"])
        .inherited()
        .apply(|style, v| {
            style.font_weight = match v.value {
                "normal" => 400,
                "bold" | "bolder" => 700,
                "lighter" => 300,
                _ => v.value.parse::<u16>().unwrap_or(style.font_weight),
            }
        })
        .copy(|style, source, _| style.font_weight = source.font_weight)
        .css_text(|style, _| style.font_weight.to_string())
        .accepts(|v| {
            matches!(v.value, "normal" | "bold" | "bolder" | "lighter")
                || v.value.parse::<u16>().is_ok()
        }),
    Property::new(&["font-style"])
        .inherited()
        .apply(|style, v| style.italic = matches!(v.value, "italic" | "oblique"))
        .copy(|style, source, _| style.italic = source.italic)
        .accepts(|v| matches!(v.value, "normal" | "italic" | "oblique")),
    Property::new(&["font-family"])
        .inherited()
        .apply(|style, v| {
            if let Some(family) = font_family::specified(v.value) {
                style.font_family = family.into();
            }
        })
        .copy(|style, source, _| style.font_family.clone_from(&source.font_family))
        .accepts(|v| font_family::parse(v.value).is_some()),
    Property::new(&["font"])
        .inherited()
        .apply(|style, v| {
            let size = v.inherited_font_size();
            apply_font_shorthand(style, v.value, size, v.viewport_width, v.viewport_height);
        })
        .copy(|style, source, _| {
            style.font_size = source.font_size;
            style.font_weight = source.font_weight;
            style.italic = source.italic;
            style.font_family.clone_from(&source.font_family);
            style.font_features.clone_from(&source.font_features);
            style.font_kerning = source.font_kerning;
            copy_font_variant(style, source);
            copy_line_height(style, source);
        })
        .accepts(|v| shorthands::font::parse(v.value).is_some()),
    Property::new(&["font-feature-settings"])
        .inherited()
        .apply(|style, v| set(&mut style.font_features, FontFeatures::parse(v.value)))
        .copy(|style, source, _| style.font_features.clone_from(&source.font_features))
        .css_text(|style, _| style.font_features.css_text())
        .accepts(|v| FontFeatures::parse(v.value).is_some()),
    Property::new(&["font-kerning"])
        .inherited()
        .apply(|style, v| set(&mut style.font_kerning, FontKerning::parse(v.value)))
        .copy(|style, source, _| style.font_kerning = source.font_kerning)
        .css_text(|style, _| style.font_kerning.css_text().into())
        .accepts(|v| FontKerning::parse(v.value).is_some()),
    Property::new(&["font-variant-ligatures"])
        .inherited()
        .apply(|style, v| set(&mut style.font_ligatures, FontLigatures::parse(v.value)))
        .copy(|style, source, _| style.font_ligatures = source.font_ligatures)
        .css_text(|style, _| style.font_ligatures.css_text())
        .accepts(|v| FontLigatures::parse(v.value).is_some()),
    Property::new(&["font-variant-numeric"])
        .inherited()
        .apply(|style, v| set(&mut style.font_numeric, FontNumeric::parse(v.value)))
        .copy(|style, source, _| style.font_numeric = source.font_numeric)
        .css_text(|style, _| style.font_numeric.css_text())
        .accepts(|v| FontNumeric::parse(v.value).is_some()),
    Property::new(&["font-variant-caps"])
        .inherited()
        .apply(|style, v| {
            let small_caps = shorthands::font::font_caps(v.value);
            set(&mut style.font_small_caps, small_caps);
        })
        .copy(|style, source, _| style.font_small_caps = source.font_small_caps)
        .css_text(|style, _| {
            if style.font_small_caps {
                "small-caps".into()
            } else {
                "normal".into()
            }
        })
        .accepts(|v| shorthands::font::font_caps(v.value).is_some()),
    Property::new(&["font-variant"])
        .inherited()
        .apply(|style, v| {
            // The shorthand resets every font-variant-* longhand, including caps.
            if let Some((ligatures, numeric)) = FontVariants::parse_shorthand(v.value) {
                style.font_ligatures = ligatures;
                style.font_numeric = numeric;
                style.font_small_caps = false;
            }
        })
        .copy(|style, source, _| copy_font_variant(style, source))
        .css_text(|style, _| FontVariants::css_text(style.font_ligatures, style.font_numeric))
        .accepts(|v| FontVariants::parse_shorthand(v.value).is_some()),
    Property::new(&["letter-spacing"])
        .inherited()
        .apply(apply_spacing)
        .copy(|style, source, name| style.copy_spacing(source, name))
        .css_text(|style, _| {
            // CSS Text 3 preserves the legacy resolved-value spelling for zero.
            if style.letter_spacing == 0.0 {
                "normal".into()
            } else {
                serialize_px(style.letter_spacing)
            }
        })
        .accepts(is_spacing),
    Property::new(&["word-spacing"])
        .inherited()
        .apply(apply_spacing)
        .copy(|style, source, name| style.copy_spacing(source, name))
        .css_text(|style, _| serialize_px(style.word_spacing))
        .accepts(is_spacing),
    Property::new(&["line-height"])
        .inherited()
        .apply(|style, v| set(&mut style.line_height_value, LineHeight::parse(v.value)))
        .copy(|style, source, _| copy_line_height(style, source))
        .css_text(|style, _| {
            if style.line_height_value == LineHeight::Normal {
                "normal".to_string()
            } else {
                serialize_px(style.line_height)
            }
        })
        .accepts(|v| {
            supports::single_component_or_calc(v.value)
                && parse_line_height(v.value, 16.0).is_some()
        }),
    Property::new(&["text-align"])
        .inherited()
        .apply(|style, v| set(&mut style.text_align, TextAlign::parse(v.value)))
        .copy(|style, source, _| style.text_align = source.text_align)
        .css_text(|style, _| style.text_align.css_text().into())
        .accepts(|v| TextAlign::parse(v.value).is_some()),
    Property::new(&["direction"])
        .inherited()
        .apply(|style, v| set(&mut style.direction, Direction::parse(v.value)))
        .copy(|style, source, _| style.direction = source.direction)
        .css_text(|style, _| style.direction.css_text().into())
        .accepts(|v| Direction::parse(v.value).is_some()),
    Property::new(&["text-transform"])
        .inherited()
        .apply(|style, v| set(&mut style.text_transform, TextTransform::parse(v.value)))
        .copy(|style, source, _| style.text_transform = source.text_transform)
        .css_text(|style, _| style.text_transform.css_text().to_string())
        .accepts(|v| TextTransform::parse(v.value).is_some()),
    Property::new(&["white-space"])
        .inherited()
        .apply(|style, v| set(&mut style.white_space, parse_white_space(v.value)))
        .copy(|style, source, _| style.white_space = source.white_space)
        .css_text(|style, _| style.white_space.css_keyword().into())
        .accepts(|v| parse_white_space(v.value).is_some()),
    Property::new(&["word-break"])
        .inherited()
        .apply(|style, v| set(&mut style.word_break, WordBreak::parse(v.value)))
        .copy(|style, source, _| style.word_break = source.word_break)
        .css_text(|style, _| style.word_break.css_keyword().into())
        .accepts(|v| WordBreak::parse(v.value).is_some()),
    // `word-wrap` is the property's legacy name.
    Property::new(&["overflow-wrap", "word-wrap"])
        .inherited()
        .apply(|style, v| set(&mut style.overflow_wrap, OverflowWrap::parse(v.value)))
        .copy(|style, source, _| style.overflow_wrap = source.overflow_wrap)
        .css_text(|style, _| style.overflow_wrap.css_keyword().into())
        .accepts(|v| OverflowWrap::parse(v.value).is_some()),
    Property::new(&["text-overflow"])
        .apply(|style, v| set(&mut style.text_overflow, TextOverflow::parse(v.value)))
        .copy(|style, source, _| style.text_overflow = source.text_overflow)
        .css_text(|style, _| style.text_overflow.css_keyword().to_string())
        .accepts(|v| TextOverflow::parse(v.value).is_some()),
    Property::new(&["-webkit-line-clamp"])
        .apply(|style, v| set(&mut style.line_clamp, LineClamp::parse(v.value)))
        .copy(|style, source, _| style.line_clamp = source.line_clamp)
        .css_text(|style, _| style.line_clamp.css_text())
        .accepts(|v| LineClamp::parse(v.value).is_some()),
    Property::new(&["-webkit-box-orient"])
        .apply(|style, v| set(&mut style.box_orient, BoxOrient::parse(v.value)))
        .copy(|style, source, _| style.box_orient = source.box_orient)
        .css_text(|style, _| style.box_orient.css_keyword().to_string())
        .accepts(|v| BoxOrient::parse(v.value).is_some()),
    Property::new(&["vertical-align"])
        .apply(|style, v| {
            let align = VerticalAlign::parse_property(v.value);
            set(&mut style.vertical_align, align);
        })
        .copy(|style, source, _| style.vertical_align = source.vertical_align)
        .css_text(|style, _| style.vertical_align.css_text(style.font_size)),
    Property::new(&["list-style", "list-style-type"])
        .inherited()
        .apply(|style, v| {
            style.list_style_type = if v
                .value
                .split_ascii_whitespace()
                .any(|token| token.eq_ignore_ascii_case("none"))
            {
                ListStyleType::None
            } else {
                ListStyleType::Disc
            };
        })
        .copy(|style, source, _| style.list_style_type = source.list_style_type)
        .accepts(|v| matches!(v.value, "none" | "disc")),
    decoration(&["text-decoration", "-webkit-text-decoration"]).copy(|style, source, _| {
        style.text_decoration_underline = source.text_decoration_underline;
        style.text_decoration = source.text_decoration;
    }),
    decoration(&["text-decoration-line", "-webkit-text-decoration-line"])
        .copy(|style, source, _| {
            style.text_decoration_underline = source.text_decoration_underline;
        })
        .css_text(|style, _| {
            if style.text_decoration_underline {
                "underline".into()
            } else {
                "none".into()
            }
        }),
    decoration(&["text-decoration-style", "-webkit-text-decoration-style"])
        .copy(|style, source, _| style.text_decoration.style = source.text_decoration.style)
        .css_text(|style, _| style.text_decoration.style.css_text().into()),
    decoration(&["text-decoration-color", "-webkit-text-decoration-color"])
        .copy(|style, source, _| style.text_decoration.color = source.text_decoration.color)
        .css_text(|style, _| serialize_color(style.text_decoration.color.unwrap_or(style.color))),
    Property::new(&["text-shadow"])
        .inherited()
        .apply(|style, v| {
            let shadows = values::box_shadow::parse_text(v.value);
            set(&mut style.text_shadows, shadows);
        })
        .copy(|style, source, _| style.text_shadows.clone_from(&source.text_shadows))
        .css_text(|style, _| paint::shadows_text(style, &style.text_shadows)),
];

fn copy_font_variant(style: &mut ComputedStyle, source: &ComputedStyle) {
    style.font_ligatures = source.font_ligatures;
    style.font_numeric = source.font_numeric;
    style.font_small_caps = source.font_small_caps;
}

fn copy_line_height(style: &mut ComputedStyle, source: &ComputedStyle) {
    style.line_height = source.line_height;
    style.line_height_value = source.line_height_value.clone();
}

fn parse_white_space(value: &str) -> Option<WhiteSpace> {
    Some(match value {
        "nowrap" => WhiteSpace::NoWrap,
        "pre" => WhiteSpace::Pre,
        "pre-wrap" => WhiteSpace::PreWrap,
        "normal" => WhiteSpace::Normal,
        _ => return None,
    })
}

fn parse_text_spacing(value: &str, font_size: f32) -> Option<f32> {
    text_spacing::SpacingValue::parse(value)
        .map(|value| value.resolve(font_size, font_size, font_size, font_size))
}
