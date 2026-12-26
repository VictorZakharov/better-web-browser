//! CSS `filter` applied to an element's painted items.
//!
//! Page painters draw straight onto the page, so a group has no pixels of its own to filter.
//! Color functions do not need any: they are linear in premultiplied color, so filtering each
//! item before it is composited gives the filtered group's result wherever no channel saturates.
//! Blur and drop shadows need the group's coverage and are painted when one image supplies it,
//! which covers icons and pictures; other groups are painted without them.
//! https://drafts.csswg.org/filter-effects-1/#FilterProperty
use super::super::*;
use crate::engine::css::{FilterStep, filter_functions::color::Operation};

#[cfg(test)]
mod tests;

const PREFIX: &str = "breeze-css-filter:";

/// Pixels derived from another document image, described by the image key itself so that
/// retained display items stay self-contained.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ImageFilter {
    Color(Vec<Operation>),
    /// A blur, or with a color the shadow the image's alpha casts. All lengths are fractions of
    /// the source: the deviation and first padding of its width, the second of its height.
    Blur {
        deviation: f32,
        padding: [f32; 2],
        shadow: Option<Color>,
    },
}

impl ImageFilter {
    fn key(&self, source: &str) -> String {
        match self {
            Self::Color(operations) => {
                let list: Vec<_> = operations.iter().map(ToString::to_string).collect();
                format!("{PREFIX}{}|{source}", list.join(","))
            }
            Self::Blur {
                deviation,
                padding: [across, down],
                shadow,
            } => {
                let color = shadow.map_or_else(String::new, |color| {
                    format!(
                        ",{},{},{},{}",
                        color.red, color.green, color.blue, color.alpha
                    )
                });
                format!("{PREFIX}blur,{deviation},{across},{down}{color}|{source}")
            }
        }
    }

    /// Splits a derived image key into its filter and the key of its source.
    pub(crate) fn parse(key: &str) -> Option<(Self, &str)> {
        let (filter, source) = key.strip_prefix(PREFIX)?.split_once('|')?;
        let Some(blur) = filter.strip_prefix("blur,") else {
            let operations = filter.split(',').map(str::parse).collect::<Result<_, _>>();
            return Some((Self::Color(operations.ok()?), source));
        };
        let mut lengths = blur.split(',');
        let mut length = || lengths.next()?.parse::<f32>().ok();
        let (deviation, padding) = (length()?, [length()?, length()?]);
        let channels: Vec<u8> = lengths.map(str::parse).collect::<Result<_, _>>().ok()?;
        let shadow = match channels[..] {
            [] => None,
            [red, green, blue, alpha] => Some(Color {
                red,
                green,
                blue,
                alpha,
            }),
            _ => return None,
        };
        Some((
            Self::Blur {
                deviation,
                padding,
                shadow,
            },
            source,
        ))
    }

    /// Pixel bytes of the image derived from a source of this size.
    pub(crate) fn derived_bytes(&self, width: u32, height: u32) -> usize {
        let (mut width, mut height) = (width as f32, height as f32);
        if let Self::Blur { padding, .. } = self {
            width += 2.0 * (padding[0] * width).round();
            height += 2.0 * (padding[1] * height).round();
        }
        width as usize * height as usize * 4
    }

    /// The box the source image fills when the derived image fills `rect`.
    pub(crate) fn source_rect(&self, rect: RectF) -> RectF {
        let Self::Blur { padding, .. } = self else {
            return rect;
        };
        let width = rect.width / (1.0 + 2.0 * padding[0]);
        let height = rect.height / (1.0 + 2.0 * padding[1]);
        RectF {
            x: rect.x + padding[0] * width,
            y: rect.y + padding[1] * height,
            width,
            height,
        }
    }
}

pub(crate) fn is_filtered_image_key(key: &str) -> bool {
    key.starts_with(PREFIX)
}

pub(crate) fn filter_color(operations: &[Operation], color: Color) -> Color {
    let mut value =
        [color.red, color.green, color.blue, color.alpha].map(|channel| f64::from(channel) / 255.0);
    for step in operations.iter().filter_map(Operation::prepare) {
        value = step.apply(value);
    }
    let [red, green, blue, alpha] = value.map(|channel| (channel * 255.0).round() as u8);
    Color {
        red,
        green,
        blue,
        alpha,
    }
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    /// Filters are applied before clipping, masking and opacity.
    /// https://drafts.csswg.org/filter-effects-1/#placement
    pub(in crate::engine::layout) fn wrap_filter(&mut self, style: &ComputedStyle, start: usize) {
        if !self.emit_paint || style.filter.is_none() || start >= self.output.items.len() {
            return;
        }
        let viewport = (self.viewport.width(), self.viewport.height());
        for step in style.filter.steps(style, viewport) {
            match step {
                FilterStep::Color(operations) => {
                    for item in &mut self.output.items[start..] {
                        filter_item(item, &operations);
                    }
                }
                FilterStep::Opacity(opacity) => self.wrap_opacity(start, opacity, None),
                FilterStep::Blur(deviation) => {
                    if deviation > 0.0
                        && let Some(index) = only_image(&self.output.items[start..])
                    {
                        let item = &mut self.output.items[start + index];
                        *item = blurred(item, deviation, None);
                    }
                }
                FilterStep::Shadow {
                    offset,
                    blur,
                    color,
                } => {
                    self.insert_image_shadow(start, offset, blur, color);
                }
            }
        }
    }

    /// Paints the shadow of the range's image under it, if the range is a single image.
    fn insert_image_shadow(&mut self, start: usize, offset: [f32; 2], blur: f32, color: Color) {
        let Some(index) = only_image(&self.output.items[start..]) else {
            return;
        };
        let index = start + index;
        let mut shadow = blurred(&self.output.items[index], blur, Some(color));
        if let DisplayItem::Image { rect, .. } = &mut shadow {
            rect.x += offset[0];
            rect.y += offset[1];
        }
        self.output.items.insert(index, shadow);
    }
}

/// Canvas and video pixels change without a new key and are painted without the filter.
fn has_stable_pixels(url: &str) -> bool {
    !url.starts_with("breeze-internal:")
}

fn filter_item(item: &mut DisplayItem, operations: &[Operation]) {
    let color = |color: &mut Color| *color = filter_color(operations, *color);
    match item {
        DisplayItem::SolidRect { color: fill, .. }
        | DisplayItem::CssBoxShadow { color: fill, .. } => color(fill),
        DisplayItem::BorderRect { colors, .. } => colors.iter_mut().for_each(color),
        DisplayItem::Text {
            color: text,
            color_owner,
            ..
        } => {
            color(text);
            // The run no longer has its owner's computed color, so it cannot be recolored alone.
            *color_owner = None;
        }
        DisplayItem::CssGradient { gradient, .. } => {
            gradient.stops.iter_mut().for_each(|(_, stop)| color(stop));
            if let crate::engine::css::images::gradient::geometry::Geometry::Solid(fill) =
                &mut gradient.geometry
            {
                color(fill);
            }
        }
        DisplayItem::Image {
            tint: Some(tint), ..
        } => color(tint),
        DisplayItem::Image { url, .. } | DisplayItem::BackgroundImage { url, .. }
            if has_stable_pixels(url) =>
        {
            *url = ImageFilter::Color(operations.to_vec()).key(url);
        }
        _ => {}
    }
}

/// The index of the group's image when nothing else in the group has pixels.
fn only_image(items: &[DisplayItem]) -> Option<usize> {
    let mut found = None;
    for (index, item) in items.iter().enumerate() {
        match item {
            DisplayItem::PaintBoundary { .. } | DisplayItem::NodeBoundary { .. } => {}
            DisplayItem::Image {
                rect,
                clip,
                url,
                tint: None,
                ..
            } if found.is_none()
                && clip.is_none_or(|clip| clip == *rect)
                && rect.width > 0.0
                && rect.height > 0.0
                && has_stable_pixels(url) =>
            {
                found = Some(index);
            }
            _ => return None,
        }
    }
    found
}

/// Three deviations hold all but 0.3% of a Gaussian's weight.
fn blurred(item: &DisplayItem, deviation: f32, shadow: Option<Color>) -> DisplayItem {
    let DisplayItem::Image { rect, url, .. } = item else {
        return item.clone();
    };
    let padding = (deviation * 3.0).ceil();
    DisplayItem::Image {
        rect: RectF {
            x: rect.x - padding,
            y: rect.y - padding,
            width: rect.width + 2.0 * padding,
            height: rect.height + 2.0 * padding,
        },
        clip: None,
        url: ImageFilter::Blur {
            deviation: deviation / rect.width,
            padding: [padding / rect.width, padding / rect.height],
            shadow,
        }
        .key(url),
        alt: String::new(),
        tint: None,
        pixelated: false,
    }
}
