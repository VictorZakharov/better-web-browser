//! One glyph's pixels, either at the font's own size or at the size, slant and
//! sub-pixel place its canvas transform gives it.

use super::{CanvasTextFonts, glyph_cache};
use crate::engine::font::shaping::SelectedFont;
use std::rc::Rc;
use swash::scale::{
    Render, Source, StrikeWith,
    image::{Content, Image},
};
use swash::zeno::{Format, Stroke, Transform, Vector};

/// Positions within a pixel are kept to a quarter of one, so a glyph has few pictures.
const PHASES: f64 = 4.0;
/// Past this size the caller stretches the font-size picture instead.
const MAX_DEVICE_SIZE: f64 = 4096.0;

/// How a glyph is drawn. `linear` is a canvas matrix `[a, b, c, d]`, applied after `size`.
#[derive(Clone, Copy)]
pub(super) struct Shape {
    pub(super) size: f32,
    pub(super) stroke: Option<f32>,
    pub(super) linear: [f32; 4],
    pub(super) phase: [u8; 2],
    pub(super) hint: bool,
}

impl Shape {
    pub(super) fn unscaled(size: f32, stroke: Option<f32>) -> Self {
        Self {
            size,
            stroke,
            linear: [1.0, 0.0, 0.0, 1.0],
            phase: [0, 0],
            hint: true,
        }
    }
}

/// Where a run's glyphs land in canvas pixels: the linear part of the transform, and the
/// place of the run's origin within its pixel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Device {
    linear: [f64; 4],
    origin: [f64; 2],
}

impl Device {
    pub(super) fn new(values: [f64; 6]) -> Option<Self> {
        let [a, b, c, d, x, y] = values;
        let determinant = a * d - b * c;
        (values.iter().all(|value| value.is_finite())
            && determinant.is_finite()
            && determinant != 0.0
            && (0.0..=1.0).contains(&x)
            && (0.0..=1.0).contains(&y))
        .then_some(Self {
            linear: [a, b, c, d],
            origin: [x, y],
        })
    }

    pub(super) fn bits(&self) -> [u64; 6] {
        let [a, b, c, d] = self.linear;
        [a, b, c, d, self.origin[0], self.origin[1]].map(f64::to_bits)
    }

    /// The shape every glyph of the run shares, or `None` where a scaled picture is needed.
    pub(super) fn shape(&self, size: f32, stroke: Option<f32>) -> Option<Shape> {
        let [a, b, c, d] = self.linear;
        let upright = b == 0.0 && c == 0.0;
        // Upright text takes its height as its size, so hinting lines up with the pixel rows.
        let scale = if upright {
            d.abs()
        } else {
            a.hypot(b).max(c.hypot(d))
        };
        let device_size = f64::from(size) * scale;
        if !device_size.is_finite() || device_size > MAX_DEVICE_SIZE {
            return None;
        }
        // The outline is stroked after it is transformed, which only a similarity allows.
        let near = |left: f64, right: f64| (left - right).abs() <= scale * 1e-6;
        let similar = near(a.hypot(b), c.hypot(d)) && near((a * c + b * d) / scale, 0.0);
        if stroke.is_some() && !similar {
            return None;
        }
        Some(Shape {
            size: device_size as f32,
            stroke: stroke.map(|width| (f64::from(width) * scale) as f32),
            linear: [a, b, c, d].map(|value| (value / scale) as f32),
            phase: [0, 0],
            hint: upright && a > 0.0 && d > 0.0,
        })
    }

    /// The pixel a glyph's origin falls in, and its place within that pixel.
    pub(super) fn place(&self, x: f64, y: f64) -> ([f64; 2], [u8; 2]) {
        let [a, b, c, d] = self.linear;
        // A baseline along the pixel grid sits on it, so every letter has the same crisp foot.
        let split = |value: f64, snap: bool| {
            let steps = if snap {
                value.round() * PHASES
            } else {
                (value * PHASES).round()
            };
            let pixel = (steps / PHASES).floor();
            (pixel, (steps - pixel * PHASES) as u8)
        };
        let (left, across) = split(a * x + c * y + self.origin[0], a == 0.0 && d == 0.0);
        let (top, down) = split(b * x + d * y + self.origin[1], b == 0.0 && c == 0.0);
        ([left, top], [across, down])
    }
}

impl CanvasTextFonts {
    pub(super) fn raster(
        &mut self,
        selected: &SelectedFont,
        glyph_id: u16,
        shape: Shape,
    ) -> Option<Rc<Image>> {
        // FontInstanceKey contains the blob/face identity and the selection's
        // weight/italic synthesis. A registry change clears the entire cache.
        let key = glyph_cache::GlyphKey {
            font: selected.instance,
            glyph: glyph_id,
            size_bits: shape.size.to_bits(),
            stroke_bits: shape.stroke.map(f32::to_bits),
            linear_bits: shape.linear.map(f32::to_bits),
            phase: shape.phase,
        };
        if let Some(image) = self.glyph_cache.get(&key) {
            return Some(image);
        }
        let mut font =
            swash::FontRef::from_index(selected.font.blob.as_ref(), selected.font.index as usize)?;
        font.key = *self
            .font_keys
            .entry((selected.font.blob.id(), selected.font.index))
            .or_insert(font.key);
        let settings = selected
            .font
            .synthesis
            .variation_settings()
            .iter()
            .map(|(tag, value)| (swash::Tag::from_be_bytes(tag.to_be_bytes()), *value));
        let coords = font
            .variations()
            .normalized_coords(settings)
            .collect::<Vec<_>>();
        let mut builder = self.scale.builder(font).size(shape.size).hint(shape.hint);
        if !coords.is_empty() {
            builder = builder.normalized_coords(&coords);
        }
        let mut scaler = builder.build();
        let transform = outline_transform(
            shape.linear,
            selected
                .font
                .synthesis
                .skew()
                .map_or(0.0, |degrees| degrees.to_radians().tan()),
        );
        let fill_sources = [
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ];
        let stroke_sources = [Source::Outline];
        let mut render = Render::new(if shape.stroke.is_some() {
            &stroke_sources
        } else {
            &fill_sources
        });
        render.format(Format::Alpha).transform(transform).embolden(
            if selected.font.synthesis.embolden() {
                shape.size * 0.02
            } else {
                0.0
            },
        );
        if let Some(width) = shape.stroke {
            render.style(Stroke::new(width));
        }
        let [across, down] = shape.phase.map(|step| f32::from(step) / PHASES as f32);
        render.offset(Vector::new(across, -down));
        let mut image = render.render(&mut scaler, glyph_id)?;
        if image.content == Content::Color && shape.phase != [0, 0] {
            // Colour layers share one box sized without the offset, which would cut their edge.
            render.offset(Vector::new(0.0, 0.0));
            image = render.render(&mut scaler, glyph_id)?;
        }
        if matches!(image.source, Source::ColorBitmap(_)) && shape.linear != [1.0, 0.0, 0.0, 1.0] {
            return None;
        }
        // Validate raster dimensions before retaining provider output, not only
        // before exporting it to JavaScript.
        let pixels = u64::from(image.placement.width) * u64::from(image.placement.height);
        if image.placement.width > crate::limits::MAX_GLYPH_RASTER_DIMENSION
            || image.placement.height > crate::limits::MAX_GLYPH_RASTER_DIMENSION
            || pixels > crate::limits::MAX_GLYPH_RASTER_PIXELS
        {
            return None;
        }
        let image = Rc::new(image);
        self.glyph_cache.insert(key, image.clone());
        Some(image)
    }
}

/// `linear` after a slant of `skew`. Outlines point up where a canvas points down.
fn outline_transform(linear: [f32; 4], skew: f32) -> Option<Transform> {
    let [a, b, c, d] = linear;
    (linear != [1.0, 0.0, 0.0, 1.0] || skew != 0.0)
        .then(|| Transform::new(a, -b, a * skew - c, d - b * skew, 0.0, 0.0))
}

#[cfg(test)]
mod tests;
