//! CSS Images 3 object sizing and positioning for replaced content.

use super::Length;
use crate::engine::css::parse_length;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ObjectFit {
    #[default]
    Fill,
    Contain,
    Cover,
    None,
    ScaleDown,
}

impl ObjectFit {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "fill" => Some(Self::Fill),
            "contain" => Some(Self::Contain),
            "cover" => Some(Self::Cover),
            "none" => Some(Self::None),
            "scale-down" => Some(Self::ScaleDown),
            _ => None,
        }
    }

    pub(crate) fn css_text(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Contain => "contain",
            Self::Cover => "cover",
            Self::None => "none",
            Self::ScaleDown => "scale-down",
        }
    }
}

/// How an image is resampled when it is painted at another size.
/// https://drafts.csswg.org/css-images-3/#the-image-rendering
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImageRendering {
    #[default]
    Auto,
    Smooth,
    HighQuality,
    CrispEdges,
    Pixelated,
}

impl ImageRendering {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "auto" => Some(Self::Auto),
            "smooth" => Some(Self::Smooth),
            "high-quality" => Some(Self::HighQuality),
            "crisp-edges" => Some(Self::CrispEdges),
            "pixelated" => Some(Self::Pixelated),
            _ => None,
        }
    }

    pub(crate) fn css_text(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Smooth => "smooth",
            Self::HighQuality => "high-quality",
            Self::CrispEdges => "crisp-edges",
            Self::Pixelated => "pixelated",
        }
    }

    /// `crisp-edges` may use any algorithm that adds no colors, and nearest neighbor is one.
    pub(crate) fn is_nearest_neighbor(self) -> bool {
        matches!(self, Self::CrispEdges | Self::Pixelated)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum PositionAxis {
    /// A percentage is relative to the leftover space, not to the element's size.
    Value(Length),
    /// Three-/four-component syntax: e.g. `right 10px bottom 20%`.
    EdgeOffset { end: bool, offset: Length },
}

impl PositionAxis {
    fn resolve(self, box_size: f32, object_size: f32, font_size: f32) -> f32 {
        let free = box_size - object_size;
        match self {
            Self::Value(value) => value.resolve(free, font_size).unwrap_or(0.0),
            Self::EdgeOffset { end, offset } => {
                let offset = offset.resolve(box_size, font_size).unwrap_or(0.0);
                if end { free - offset } else { offset }
            }
        }
    }

    fn resolve_relative_units(self, width: f32, height: f32, root_font_size: f32) -> Self {
        let resolve = |value: Length| {
            value
                .resolve_root_font_units(root_font_size)
                .resolve_viewport_units(width, height)
        };
        match self {
            Self::Value(value) => Self::Value(resolve(value)),
            Self::EdgeOffset { end, offset } => Self::EdgeOffset {
                end,
                offset: resolve(offset),
            },
        }
    }

    fn css_text(self, start: &str, end: &str, font_size: f32) -> String {
        match self {
            Self::Value(value) => super::super::cssom::serialize_scroll_spacing(value, font_size),
            Self::EdgeOffset { end: false, offset } => {
                format!(
                    "{start} {}",
                    super::super::cssom::serialize_scroll_spacing(offset, font_size)
                )
            }
            Self::EdgeOffset { end: true, offset } => {
                format!(
                    "{end} {}",
                    super::super::cssom::serialize_scroll_spacing(offset, font_size)
                )
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ObjectPosition {
    horizontal: PositionAxis,
    vertical: PositionAxis,
}

impl Default for ObjectPosition {
    fn default() -> Self {
        Self {
            horizontal: PositionAxis::Value(Length::Percent(50.0)),
            vertical: PositionAxis::Value(Length::Percent(50.0)),
        }
    }
}

impl ObjectPosition {
    pub(crate) fn apply_zoom(&mut self, scale: f32) {
        for axis in [&mut self.horizontal, &mut self.vertical] {
            match axis {
                PositionAxis::Value(value) | PositionAxis::EdgeOffset { offset: value, .. } => {
                    *value = super::zoom::length(value, scale);
                }
            }
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        let tokens = position_tokens(value)?;
        match tokens.as_slice() {
            [only] => Self::one(only),
            [first, second] => Self::two(first, second),
            [_, _, _] | [_, _, _, _] => Self::edge_offsets(&tokens),
            _ => None,
        }
    }

    pub(crate) fn resolve(
        self,
        box_width: f32,
        box_height: f32,
        object_width: f32,
        object_height: f32,
        font_size: f32,
    ) -> (f32, f32) {
        (
            self.horizontal.resolve(box_width, object_width, font_size),
            self.vertical.resolve(box_height, object_height, font_size),
        )
    }

    pub(crate) fn resolve_relative_units(
        self,
        width: f32,
        height: f32,
        root_font_size: f32,
    ) -> Self {
        Self {
            horizontal: self
                .horizontal
                .resolve_relative_units(width, height, root_font_size),
            vertical: self
                .vertical
                .resolve_relative_units(width, height, root_font_size),
        }
    }

    pub(crate) fn css_text(self, font_size: f32) -> String {
        format!(
            "{} {}",
            self.horizontal.css_text("left", "right", font_size),
            self.vertical.css_text("top", "bottom", font_size)
        )
    }

    fn one(token: &str) -> Option<Self> {
        let center = PositionAxis::Value(Length::Percent(50.0));
        if token == "center" {
            return Some(Self::default());
        }
        if let Some(horizontal) = horizontal_keyword(token) {
            return Some(Self {
                horizontal,
                vertical: center,
            });
        }
        if let Some(vertical) = vertical_keyword(token) {
            return Some(Self {
                horizontal: center,
                vertical,
            });
        }
        Some(Self {
            horizontal: PositionAxis::Value(parse_length(token)?),
            vertical: center,
        })
    }

    fn two(first: &str, second: &str) -> Option<Self> {
        let vertical_first = vertical_keyword(first).is_some()
            || (first == "center" && horizontal_keyword(second).is_some());
        let (horizontal, vertical) = if vertical_first {
            (second, first)
        } else {
            (first, second)
        };
        // Two `center` keywords are not accepted.
        if horizontal == "center" && vertical == "center" {
            return None;
        }
        Some(Self {
            horizontal: axis_value(horizontal, horizontal_keyword)?,
            vertical: axis_value(vertical, vertical_keyword)?,
        })
    }

    fn edge_offsets(mut tokens: &[&str]) -> Option<Self> {
        // The horizontal and the vertical axis.
        let mut axes = [None, None];
        let mut centers = 0;
        let mut has_offset = false;
        while let Some((keyword, rest)) = tokens.split_first() {
            tokens = rest;
            if *keyword == "center" {
                centers += 1;
                continue;
            }
            let (axis, value) = edge(keyword)?;
            if axes[axis].is_some() {
                return None;
            }
            axes[axis] = Some(value);
            if let Some(offset) = rest.first().and_then(|token| parse_length(token)) {
                axes[axis] = Some(PositionAxis::EdgeOffset {
                    end: matches!(*keyword, "right" | "bottom"),
                    offset,
                });
                has_offset = true;
                tokens = &rest[1..];
            }
        }
        for _ in 0..centers {
            let missing = axes.iter_mut().find(|axis| axis.is_none())?;
            *missing = Some(PositionAxis::Value(Length::Percent(50.0)));
        }
        let [horizontal, vertical] = axes;
        has_offset.then_some(Self {
            horizontal: horizontal?,
            vertical: vertical?,
        })
    }
}

fn axis_value(token: &str, keyword: impl Fn(&str) -> Option<PositionAxis>) -> Option<PositionAxis> {
    if token == "center" {
        return Some(PositionAxis::Value(Length::Percent(50.0)));
    }
    keyword(token).or_else(|| parse_length(token).map(PositionAxis::Value))
}

/// The index of the axis that an edge keyword belongs to, and its position there.
fn edge(keyword: &str) -> Option<(usize, PositionAxis)> {
    horizontal_keyword(keyword)
        .map(|value| (0, value))
        .or_else(|| vertical_keyword(keyword).map(|value| (1, value)))
}

fn horizontal_keyword(value: &str) -> Option<PositionAxis> {
    match value {
        "left" => Some(PositionAxis::Value(Length::Percent(0.0))),
        "right" => Some(PositionAxis::Value(Length::Percent(100.0))),
        _ => None,
    }
}

fn vertical_keyword(value: &str) -> Option<PositionAxis> {
    match value {
        "top" => Some(PositionAxis::Value(Length::Percent(0.0))),
        "bottom" => Some(PositionAxis::Value(Length::Percent(100.0))),
        _ => None,
    }
}

/// Split CSS whitespace only outside functions, preserving `calc(50% + 1em)`.
fn position_tokens(value: &str) -> Option<Vec<&str>> {
    let mut depth = 0;
    let mut start = None;
    let mut tokens = Vec::new();
    for (index, character) in value.char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                if depth == 0 {
                    return None;
                }
                depth -= 1;
            }
            ',' | '/' if depth == 0 => return None,
            _ => {}
        }
        if character.is_whitespace() && depth == 0 {
            if let Some(start) = start.take() {
                tokens.push(&value[start..index]);
            }
        } else if start.is_none() {
            start = Some(index);
        }
    }
    if depth != 0 {
        return None;
    }
    if let Some(start) = start {
        tokens.push(&value[start..]);
    }
    (1..=4).contains(&tokens.len()).then_some(tokens)
}
