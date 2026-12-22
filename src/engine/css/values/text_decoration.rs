//! Paint-only details of an element's text decoration lines.
//! https://drafts.csswg.org/css-text-decor-3/#text-decoration-property
use super::super::{Color, ComputedStyle, borrowed_components, parse_color};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum DecorationStyle {
    #[default]
    Solid,
    Double,
    Dotted,
    Dashed,
    Wavy,
}

/// The line's own color (`None` is `currentcolor`) and style. Neither property is inherited.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct TextDecoration {
    pub(crate) style: DecorationStyle,
    pub(crate) color: Option<Color>,
}

impl DecorationStyle {
    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "solid" => Self::Solid,
            "double" => Self::Double,
            "dotted" => Self::Dotted,
            "dashed" => Self::Dashed,
            "wavy" => Self::Wavy,
            _ => return None,
        })
    }

    pub(crate) const fn css_text(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Double => "double",
            Self::Dotted => "dotted",
            Self::Dashed => "dashed",
            Self::Wavy => "wavy",
        }
    }
}

struct Shorthand {
    underline: bool,
    decoration: TextDecoration,
}

fn color(value: &str) -> Option<Option<Color>> {
    if value.eq_ignore_ascii_case("currentcolor") {
        Some(None)
    } else {
        parse_color(value).map(Some)
    }
}

fn shorthand(value: &str) -> Option<Shorthand> {
    let mut result = Shorthand {
        underline: false,
        decoration: TextDecoration::default(),
    };
    let parts = borrowed_components(value)?;
    if parts.is_empty() {
        return None;
    }
    for part in parts {
        if let Some(style) = DecorationStyle::parse(part) {
            result.decoration.style = style;
        } else if part == "underline" {
            result.underline = true;
        } else if matches!(part, "none" | "overline" | "line-through" | "blink") {
            // Only underlines are painted.
        } else if matches!(part, "auto" | "from-font") || super::super::parse_length(part).is_some()
        {
            // The automatic thickness is always used.
        } else {
            result.decoration.color = color(part)?;
        }
    }
    Some(result)
}

pub(in crate::engine::css) fn apply(style: &mut ComputedStyle, name: &str, value: &str) {
    match name.strip_prefix("-webkit-").unwrap_or(name) {
        "text-decoration" => {
            if let Some(parsed) = shorthand(value) {
                style.text_decoration_underline = parsed.underline;
                style.text_decoration = parsed.decoration;
            }
        }
        "text-decoration-line" => {
            style.text_decoration_underline = value
                .split_ascii_whitespace()
                .any(|line| line == "underline");
        }
        "text-decoration-style" => {
            if let Some(parsed) = DecorationStyle::parse(value) {
                style.text_decoration.style = parsed;
            }
        }
        "text-decoration-color" => {
            if let Some(parsed) = color(value) {
                style.text_decoration.color = parsed;
            }
        }
        _ => {}
    }
}

/// Whether the painted result honors the whole value, for `CSS.supports()`.
pub(in crate::engine::css) fn valid(name: &str, value: &str) -> bool {
    match name.strip_prefix("-webkit-").unwrap_or(name) {
        "text-decoration" => {
            shorthand(value).is_some()
                && borrowed_components(value).is_some_and(|parts| {
                    parts.iter().all(|part| {
                        !matches!(
                            *part,
                            "overline" | "line-through" | "blink" | "double" | "wavy"
                        ) && super::super::parse_length(part).is_none()
                    })
                })
        }
        "text-decoration-line" => matches!(value, "none" | "underline"),
        "text-decoration-style" => matches!(value, "solid" | "dotted" | "dashed"),
        "text-decoration-color" => color(value).is_some(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn applied(name: &str, value: &str) -> ComputedStyle {
        let mut style = ComputedStyle::initial();
        apply(&mut style, name, value);
        style
    }

    #[test]
    fn shorthand_sets_line_style_and_color_in_any_order_and_resets_the_rest() {
        let mut style = applied("text-decoration", "dashed #b79670 underline");
        assert!(style.text_decoration_underline);
        assert_eq!(style.text_decoration.style, DecorationStyle::Dashed);
        assert_eq!(style.text_decoration.color, Some(Color::rgb(183, 150, 112)));
        apply(&mut style, "text-decoration", "underline nonsense");
        assert_eq!(style.text_decoration.style, DecorationStyle::Dashed);
        apply(&mut style, "text-decoration", "none");
        assert!(!style.text_decoration_underline);
        assert_eq!(style.text_decoration, TextDecoration::default());
        let style = applied(
            "-webkit-text-decoration",
            "underline dotted currentcolor 2px",
        );
        assert_eq!(style.text_decoration.style, DecorationStyle::Dotted);
        assert_eq!(style.text_decoration.color, None);
    }

    #[test]
    fn support_queries_only_claim_painted_decorations() {
        assert!(valid("text-decoration", "underline dashed red"));
        assert!(!valid("text-decoration", "underline wavy"));
        assert!(!valid("text-decoration", "line-through"));
        assert!(valid("text-decoration-style", "dotted"));
        assert!(!valid("text-decoration-style", "double"));
    }
}
