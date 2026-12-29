//! Border line styles. A border without one has no width, whatever `border-width` says.
//! https://www.w3.org/TR/css-backgrounds-3/#border-style
use super::*;

/// The engine draws every visible style as a solid line, but keeps the declared keyword.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LineStyle {
    #[default]
    None,
    Hidden,
    Solid,
    Dotted,
    Dashed,
    Double,
    Groove,
    Ridge,
    Inset,
    Outset,
}

const KEYWORDS: [(LineStyle, &str); 10] = [
    (LineStyle::None, "none"),
    (LineStyle::Hidden, "hidden"),
    (LineStyle::Solid, "solid"),
    (LineStyle::Dotted, "dotted"),
    (LineStyle::Dashed, "dashed"),
    (LineStyle::Double, "double"),
    (LineStyle::Groove, "groove"),
    (LineStyle::Ridge, "ridge"),
    (LineStyle::Inset, "inset"),
    (LineStyle::Outset, "outset"),
];

impl LineStyle {
    pub(in crate::engine::css) fn parse(value: &str) -> Option<Self> {
        KEYWORDS
            .iter()
            .find(|(_, keyword)| value.trim().eq_ignore_ascii_case(keyword))
            .map(|(style, _)| *style)
    }

    pub(in crate::engine::css) fn as_css(self) -> &'static str {
        KEYWORDS
            .iter()
            .find(|(style, _)| *style == self)
            .map_or("none", |(_, keyword)| keyword)
    }

    pub(in crate::engine::css) const fn is_visible(self) -> bool {
        !matches!(self, Self::None | Self::Hidden)
    }

    /// Whether the engine draws the style exactly as declared.
    pub(in crate::engine::css) const fn is_exact(self) -> bool {
        matches!(self, Self::None | Self::Hidden | Self::Solid)
    }
}

/// Top, right, bottom and left of a `border-style` value.
pub(in crate::engine::css) fn sides(value: &str) -> Option<[LineStyle; 4]> {
    let parts = components(value)?;
    let styles = parts
        .iter()
        .map(|part| LineStyle::parse(part))
        .collect::<Option<Vec<_>>>()?;
    let top = *styles.first()?;
    let right = *styles.get(1).unwrap_or(&top);
    let bottom = *styles.get(2).unwrap_or(&top);
    let left = *styles.get(3).unwrap_or(&right);
    (styles.len() <= 4).then_some([top, right, bottom, left])
}

pub(in crate::engine::css) fn side(property: &str) -> usize {
    match property {
        "border-top-style" => 0,
        "border-right-style" => 1,
        "border-bottom-style" => 2,
        _ => 3,
    }
}

impl ComputedStyle {
    /// Every element starts with `medium` borders that have no line style.
    pub(in crate::engine::css) fn reset_borders(&mut self) {
        self.border_width = uniform_edges(Length::Px(3.0));
        self.border_styles = [LineStyle::None; 4];
    }

    pub(in crate::engine::css) fn drop_unstyled_borders(&mut self) {
        let [top, right, bottom, left] = self.border_styles.map(LineStyle::is_visible);
        let width = &mut self.border_width;
        for (visible, side) in [
            (top, &mut width.top),
            (right, &mut width.right),
            (bottom, &mut width.bottom),
            (left, &mut width.left),
        ] {
            if !visible {
                *side = Length::Px(0.0);
            }
        }
    }
}

#[cfg(test)]
mod tests;
