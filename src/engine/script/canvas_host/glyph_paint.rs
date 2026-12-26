//! Paint an owned shaped-glyph packet without crossing V8 once per destination
//! pixel. Shaping and glyph placement are already resolved; this operation has
//! no author callbacks and commits no partial result on malformed input.

use super::{JsValue, MAX_CANVAS_PIXELS, composite::Operator};
use serde::Deserialize;
use std::borrow::Cow;

pub(super) mod shadow;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    width: u32,
    height: u32,
    region: [u32; 4],
    inverse: [f64; 6],
    scale: f64,
    opacity: f64,
    operator: String,
    paint: [f64; 4],
    opaque: bool,
    stroke: bool,
}

struct Glyph<'a> {
    x: f64,
    y: f64,
    width: u32,
    height: u32,
    bounds: [u32; 4],
    color: bool,
    data: &'a [u8],
}

fn integer(value: &JsValue) -> Option<u32> {
    let number = value.as_number()?;
    (number.is_finite() && number >= 0.0 && number <= f64::from(u32::MAX) && number.fract() == 0.0)
        .then_some(number as u32)
}

fn glyph(value: &JsValue) -> Option<Glyph<'_>> {
    let JsValue::Array(parts) = value else {
        return None;
    };
    let [x, y, width, height, bounds, color, data] = parts.as_slice() else {
        return None;
    };
    let glyph = Glyph {
        x: x.as_number()?,
        y: y.as_number()?,
        width: integer(width)?,
        height: integer(height)?,
        bounds: glyph_bounds(bounds)?,
        color: color.as_boolean()?,
        data: data.as_bytes()?,
    };
    glyph.is_admitted().then_some(glyph)
}

fn glyph_bounds(value: &JsValue) -> Option<[u32; 4]> {
    let JsValue::Array(bounds) = value else {
        return None;
    };
    let [left, top, right, bottom] = bounds.as_slice() else {
        return None;
    };
    Some([
        integer(left)?,
        integer(top)?,
        integer(right)?,
        integer(bottom)?,
    ])
}

impl Glyph<'_> {
    fn is_admitted(&self) -> bool {
        let pixels = u64::from(self.width) * u64::from(self.height);
        self.x.is_finite()
            && self.y.is_finite()
            && (1..=crate::limits::MAX_GLYPH_RASTER_DIMENSION).contains(&self.width)
            && (1..=crate::limits::MAX_GLYPH_RASTER_DIMENSION).contains(&self.height)
            && pixels <= crate::limits::MAX_GLYPH_RASTER_PIXELS
            && self.data.len() as u64 == pixels * if self.color { 4 } else { 1 }
    }
}

pub(super) fn paint(args: &[JsValue]) -> JsValue {
    let Some(destination) = args.get(2).and_then(JsValue::as_bytes) else {
        return JsValue::Null;
    };
    finish(args, Cow::Borrowed(destination))
}

pub(super) fn paint_owned(args: &mut [JsValue]) -> JsValue {
    let Some(destination) = super::owned_pixels::take(args, 2) else {
        return JsValue::Null;
    };
    finish(args, Cow::Owned(destination))
}

fn finish(args: &[JsValue], destination: Cow<'_, [u8]>) -> JsValue {
    let Some(JsValue::String(encoded)) = args.get(1) else {
        return JsValue::Null;
    };
    if encoded.len() > 2048 {
        return JsValue::Null;
    }
    let Some(JsValue::Array(glyphs)) = args.get(3) else {
        return JsValue::Null;
    };
    let Some(clip) = clip(args) else {
        return JsValue::Null;
    };
    serde_json::from_str::<Request>(encoded)
        .ok()
        .and_then(|request| render_destination(&request, destination, glyphs, clip))
        .map_or(JsValue::Null, JsValue::Bytes)
}

#[cfg(test)]
fn render(
    request: &Request,
    destination: &[u8],
    glyphs: &[JsValue],
    clip: Option<&[u8]>,
) -> Option<Vec<u8>> {
    render_destination(request, Cow::Borrowed(destination), glyphs, clip)
}

/// Whether painting these arguments, all but the pixels, cannot fail.
pub(super) fn is_certain(args: &[JsValue], region: [usize; 4]) -> bool {
    let (Some(JsValue::String(encoded)), Some(JsValue::Array(glyphs))) = (args.get(1), args.get(3))
    else {
        return false;
    };
    let Some(clip) = clip(args) else {
        return false;
    };
    encoded.len() <= 2048
        && serde_json::from_str::<Request>(encoded).is_ok_and(|request| {
            // The queue composes other operators itself, and so would apply them twice.
            request.operator == "source-over"
                && request.region.map(|edge| edge as usize) == region
                && admitted(&request, glyphs, clip).is_some()
        })
}

fn clip(args: &[JsValue]) -> Option<Option<&[u8]>> {
    match args.get(4)? {
        JsValue::Null => Some(None),
        value => value.as_bytes().map(Some),
    }
}

impl Request {
    fn has_valid_region(&self) -> bool {
        let [left, top, right, bottom] = self.region;
        left < right && top < bottom && right <= self.width && bottom <= self.height
    }

    fn has_valid_paint(&self) -> bool {
        self.scale.is_finite()
            && self.scale > 0.0
            && (0.0..=1.0).contains(&self.opacity)
            && self.inverse.iter().all(|value| value.is_finite())
            && self.paint.iter().all(|value| (0.0..=255.0).contains(value))
    }

    /// Whether the glyphs stay inside the canvas and within the limits of one packet.
    fn check_glyphs(&self, glyphs: &[Glyph<'_>]) -> Option<()> {
        let mut byte_count = 0usize;
        let mut work = 0u64;
        for glyph in glyphs {
            let [left, top, right, bottom] = glyph.bounds;
            if left > right || top > bottom || right > self.width || bottom > self.height {
                return None;
            }
            byte_count = byte_count.checked_add(glyph.data.len())?;
            work = work.checked_add(u64::from(right - left) * u64::from(bottom - top))?;
            if byte_count > 16 * 1024 * 1024 || work > 64 * 1024 * 1024 {
                return None;
            }
        }
        Some(())
    }
}

/// Checks everything but the pixels.
fn admitted<'a>(
    request: &Request,
    glyphs: &'a [JsValue],
    clip: Option<&[u8]>,
) -> Option<Vec<Glyph<'a>>> {
    let pixels = (request.width as usize).checked_mul(request.height as usize)?;
    let is_admitted = request.has_valid_region()
        && (1..=MAX_CANVAS_PIXELS).contains(&pixels)
        && glyphs.len() <= 4096
        && clip.is_none_or(|clip| clip.len() == pixels.div_ceil(8))
        && request.has_valid_paint();
    if !is_admitted {
        return None;
    }
    Operator::parse(&request.operator)?;
    // Validate the entire packet before allocating or painting any destination.
    let glyphs = glyphs.iter().map(glyph).collect::<Option<Vec<_>>>()?;
    request.check_glyphs(&glyphs)?;
    Some(glyphs)
}

/// Paints glyphs into the pixels of the request's region.
struct Painter<'a> {
    request: &'a Request,
    operator: Operator,
    clip: Option<&'a [u8]>,
    region_width: usize,
    /// Upright text takes a texel's column from x alone and its row from y alone. Find each
    /// once, by the same arithmetic, instead of rounding both again for every pixel.
    upright: bool,
}

impl Painter<'_> {
    #[inline]
    fn texel_x(&self, px: u32, py: u32, glyph: &Glyph<'_>) -> f64 {
        let [a, _, c, _, e, _] = self.request.inverse;
        let ux = a * (f64::from(px) + 0.5) + c * (f64::from(py) + 0.5) + e;
        ((ux - glyph.x) / self.request.scale).floor()
    }

    #[inline]
    fn texel_y(&self, px: u32, py: u32, glyph: &Glyph<'_>) -> f64 {
        let [_, b, _, d, _, f] = self.request.inverse;
        let uy = b * (f64::from(px) + 0.5) + d * (f64::from(py) + 0.5) + f;
        (uy - glyph.y).floor()
    }

    fn paint(&self, glyph: &Glyph<'_>, columns: &mut Vec<f64>, output: &mut [u8]) {
        let request = self.request;
        let [region_left, region_top, region_right, region_bottom] = request.region;
        let [left, top, right, bottom] = glyph.bounds;
        columns.clear();
        if self.upright {
            columns.extend((left..right).map(|px| self.texel_x(px, top, glyph)));
        }
        for py in top.max(region_top)..bottom.min(region_bottom) {
            let row = self.texel_y(left, py, glyph);
            for px in left.max(region_left)..right.min(region_right) {
                let index = py as usize * request.width as usize + px as usize;
                if self
                    .clip
                    .is_some_and(|bits| bits[index / 8] & (1 << (index % 8)) == 0)
                {
                    continue;
                }
                // Keep the scalar evaluation order at transformed texel boundaries.
                let (sx, sy) = if self.upright {
                    (columns[(px - left) as usize], row)
                } else {
                    (self.texel_x(px, py, glyph), self.texel_y(px, py, glyph))
                };
                let Some(color) = glyph
                    .texel(sx, sy)
                    .and_then(|source| glyph.color_at(source, request))
                else {
                    continue;
                };
                let region_index =
                    (py - region_top) as usize * self.region_width + (px - region_left) as usize;
                self.operator.pixel_with_alpha(
                    &mut output[region_index * 4..region_index * 4 + 4],
                    color,
                    request.opacity,
                    request.opaque,
                );
            }
        }
    }
}

impl Glyph<'_> {
    #[inline]
    fn texel(&self, sx: f64, sy: f64) -> Option<usize> {
        let is_inside =
            sx >= 0.0 && sy >= 0.0 && sx < f64::from(self.width) && sy < f64::from(self.height);
        is_inside.then_some(sy as usize * self.width as usize + sx as usize)
    }

    /// The paint for one texel, or `None` where the glyph leaves the canvas as it is.
    #[inline]
    fn color_at(&self, source: usize, request: &Request) -> Option<[f64; 4]> {
        let coverage = if self.color {
            self.data[source * 4 + 3]
        } else {
            self.data[source]
        };
        if coverage == 0 {
            return None;
        }
        let mut color = request.paint;
        if self.color && !request.stroke {
            color = std::array::from_fn(|channel| f64::from(self.data[source * 4 + channel]));
        } else if !self.color {
            color[3] *= f64::from(coverage) / 255.0;
        }
        Some(color)
    }
}

fn render_destination(
    request: &Request,
    destination: Cow<'_, [u8]>,
    glyphs: &[JsValue],
    clip: Option<&[u8]>,
) -> Option<Vec<u8>> {
    let glyphs = admitted(request, glyphs, clip)?;
    let [region_left, region_top, region_right, region_bottom] = request.region;
    let region_width = (region_right - region_left) as usize;
    let region_pixels = region_width.checked_mul((region_bottom - region_top) as usize)?;
    let operator = Operator::parse(&request.operator)?;
    if destination.len() != region_pixels.checked_mul(4)?
        || request.opaque && destination.chunks_exact(4).any(|pixel| pixel[3] != 255)
    {
        return None;
    }
    let mut output = destination.into_owned();
    let [_, b, c, ..] = request.inverse;
    let painter = Painter {
        request,
        operator,
        clip,
        region_width,
        upright: b == 0.0 && c == 0.0,
    };
    let mut columns = Vec::new();
    for glyph in &glyphs {
        painter.paint(glyph, &mut columns, &mut output);
    }
    Some(output)
}

#[cfg(test)]
mod tests;
