//! The computed `filter` list, resolved to paint operations when its box is painted.
//! https://drafts.csswg.org/filter-effects-1/#FilterProperty
use super::super::filter_functions::{self, Argument, Environment, color};
use super::super::{Color, ComputedStyle};
use std::sync::Arc;

/// `None` is `none`. References to SVG filters keep their stacking context and containing block
/// but are not painted.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct FilterList(Option<Arc<str>>);

/// One paint step. Adjacent color functions share a step so their intermediate results are not
/// rounded to eight bits.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FilterStep {
    Color(Vec<color::Operation>),
    Opacity(f32),
    /// Standard deviation in CSS pixels.
    Blur(f32),
    Shadow {
        offset: [f32; 2],
        blur: f32,
        color: Color,
    },
}

impl FilterList {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        if value.eq_ignore_ascii_case("none") {
            return Some(Self(None));
        }
        let references_svg = value.to_ascii_lowercase().contains("url(") && value.ends_with(')');
        (references_svg || filter_functions::parse(value, Environment::default()).is_some())
            .then(|| Self(Some(value.into())))
    }

    pub(crate) fn is_none(&self) -> bool {
        self.0.is_none()
    }

    pub(crate) fn css_text(&self) -> &str {
        self.0.as_deref().unwrap_or("none")
    }

    pub(crate) fn steps(&self, style: &ComputedStyle, viewport: (f32, f32)) -> Vec<FilterStep> {
        let Some(source) = self.0.as_deref() else {
            return Vec::new();
        };
        // Computed font sizes include CSS zoom, but the authored lengths here do not yet.
        let zoom = style.effective_zoom.max(f32::EPSILON);
        let environment = Environment {
            font_size: style.font_size / zoom,
            root_font_size: style.root_font_size / zoom,
            viewport_width: viewport.0,
            viewport_height: viewport.1,
            current_color: style.color,
        };
        let mut steps = Vec::new();
        for operation in filter_functions::parse(source, environment).unwrap_or_default() {
            let step = match (operation.name, operation.value) {
                ("opacity", Argument::Scalar(value)) => FilterStep::Opacity(value),
                ("blur", Argument::Scalar(value)) => FilterStep::Blur(value * zoom),
                (name, Argument::Scalar(value)) => {
                    let Some(operation) = color::Operation::named(name, value) else {
                        continue;
                    };
                    if let Some(FilterStep::Color(operations)) = steps.last_mut() {
                        operations.push(operation);
                        continue;
                    }
                    FilterStep::Color(vec![operation])
                }
                (
                    _,
                    Argument::Shadow {
                        x,
                        y,
                        blur,
                        channels: [red, green, blue, alpha],
                        ..
                    },
                ) => FilterStep::Shadow {
                    offset: [x * zoom, y * zoom],
                    blur: blur * zoom,
                    color: Color {
                        red,
                        green,
                        blue,
                        alpha,
                    },
                },
            };
            steps.push(step);
        }
        steps
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_filter_functions_references_and_none_are_accepted() {
        for value in [
            "none",
            "NONE",
            "blur(4px)",
            "hue-rotate(90deg) saturate(.8)",
            "url(#a)",
        ] {
            assert!(FilterList::parse(value).is_some(), "{value}");
        }
        for value in ["", "red", "blur(4)", "glow(3px)", "saturate(-1)"] {
            assert!(FilterList::parse(value).is_none(), "{value}");
        }
    }

    #[test]
    fn adjacent_color_functions_share_a_step_and_other_functions_keep_their_order() {
        let style = ComputedStyle::initial();
        let list = FilterList::parse(
            "saturate(2) hue-rotate(90deg) blur(1em) opacity(50%) drop-shadow(1px 2px 3px red) invert(1)",
        )
        .unwrap();
        let steps = list.steps(&style, (800.0, 600.0));
        assert!(matches!(&steps[0], FilterStep::Color(operations) if operations.len() == 2));
        assert_eq!(steps[1], FilterStep::Blur(style.font_size));
        assert_eq!(steps[2], FilterStep::Opacity(0.5));
        assert!(
            matches!(steps[3], FilterStep::Shadow { offset: [1.0, 2.0], blur: 3.0, color }
            if color == Color::rgb(255, 0, 0))
        );
        assert!(matches!(&steps[4], FilterStep::Color(operations) if operations.len() == 1));
        assert_eq!(steps.len(), 5);
    }
}
