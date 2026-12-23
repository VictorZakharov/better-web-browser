//! Paint-only decorations and scroll chrome do not participate in sizing.
use super::*;

pub(super) fn apply(style: &mut ComputedStyle, name: &str, value: &str) -> bool {
    match name {
        "fill" | "stroke" => {
            if let Some(paint) = values::svg_paint::SvgPaint::parse(value) {
                if name == "fill" {
                    style.svg_fill = paint;
                } else {
                    style.svg_stroke = paint;
                }
            }
        }
        "appearance" | "-webkit-appearance" => {
            if let Some(appearance) = Appearance::parse(value) {
                style.appearance = appearance;
            }
        }
        "cursor" => {
            if let Some(cursor) = Cursor::parse(value) {
                style.cursor = cursor;
            }
        }
        "accent-color" => {
            if let Some(accent) = AccentColor::parse(value) {
                style.accent_color = accent;
            }
        }
        "mask-position"
        | "-webkit-mask-position"
        | "mask-size"
        | "-webkit-mask-size"
        | "mask-repeat"
        | "-webkit-mask-repeat"
        | "mask-composite"
        | "-webkit-mask-composite" => {
            shorthands::background::apply_mask(style, name, value, "");
        }
        "isolation" => {
            if matches!(value, "auto" | "isolate") {
                style.isolated = value == "isolate";
            }
        }
        "box-shadow" => {
            if let Some(shadows) = values::box_shadow::parse(value) {
                style.box_shadows = shadows;
            }
        }
        "text-shadow" => {
            if let Some(shadows) = values::box_shadow::parse_text(value) {
                style.text_shadows = shadows;
            }
        }
        "scrollbar-width" => {
            if let Some(width) = values::scrollbars::ScrollbarWidth::parse(value) {
                style.scrollbar_width = width;
            }
        }
        "scrollbar-color" => {
            if let Some(colors) = values::scrollbars::colors(value) {
                style.scrollbar_color = colors;
            }
        }
        _ => return false,
    }
    true
}
