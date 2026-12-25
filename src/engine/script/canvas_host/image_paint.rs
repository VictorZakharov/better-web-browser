//! Drawing one image onto a canvas bitmap, using the Canvas straight-alpha sampling contract.
//! Geometry and clipping are already resolved by Canvas. A draw takes its own copy of the texels
//! it can reach, so the source may change while the draw waits on the tape, and it touches only
//! the pixels under the image.
use super::{MAX_CANVAS_PIXELS, composite::Operator};
use sample::Texels;
use serde::Deserialize;

mod blit;
pub(super) mod sample;
mod scalar;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    width: u32,
    height: u32,
    source_width: u32,
    source_height: u32,
    bounds: [u32; 4],
    inverse: [f64; 6],
    source: [f64; 4],
    destination: [f64; 4],
    opacity: f64,
    smooth: bool,
    operator: String,
}

fn bitmap_pixels(width: u32, height: u32, bytes: usize) -> Option<usize> {
    let pixels = (width as usize).checked_mul(height as usize)?;
    (width > 0 && height > 0 && pixels <= MAX_CANVAS_PIXELS && bytes == pixels.checked_mul(4)?)
        .then_some(pixels)
}

/// An admitted draw, which can no longer be declined.
pub(in crate::engine::script) struct Draw {
    request: Request,
    operator: Operator,
    texels: Vec<u8>,
    kept: [u32; 4],
}

impl Draw {
    /// `target` and `clip` are the byte lengths of the bitmap and of its clip.
    pub(in crate::engine::script) fn new(
        encoded: &str,
        source: &[u8],
        target: usize,
        clip: Option<usize>,
    ) -> Option<Self> {
        if encoded.len() > 2048 {
            return None;
        }
        Self::admit(serde_json::from_str(encoded).ok()?, source, target, clip)
    }

    fn admit(request: Request, source: &[u8], target: usize, clip: Option<usize>) -> Option<Self> {
        let pixels = bitmap_pixels(request.width, request.height, target)?;
        bitmap_pixels(request.source_width, request.source_height, source.len())?;
        let operator = Operator::parse(&request.operator)?;
        let [left, top, right, bottom] = request.bounds;
        if left > right
            || top > bottom
            || right > request.width
            || bottom > request.height
            || clip.is_some_and(|length| length != pixels.div_ceil(8))
            || !request.opacity.is_finite()
            || !(0.0..=1.0).contains(&request.opacity)
            || request
                .inverse
                .iter()
                .chain(&request.source)
                .chain(&request.destination)
                .any(|value| !value.is_finite())
            || request.source[2] <= 0.0
            || request.source[3] <= 0.0
            || request.destination[2] <= 0.0
            || request.destination[3] <= 0.0
        {
            return None;
        }
        let kept = reachable(&request);
        let [left, top, right, bottom] = kept.map(|edge| edge as usize);
        let stride = request.source_width as usize * 4;
        let mut texels = Vec::with_capacity((right - left) * (bottom - top) * 4);
        for row in source[top * stride..bottom * stride].chunks_exact(stride) {
            texels.extend_from_slice(&row[left * 4..right * 4]);
        }
        Some(Self {
            request,
            operator,
            texels,
            kept,
        })
    }

    /// The pixels it paints, and those it holds until then, which weigh more.
    pub(in crate::engine::script) fn weight(&self) -> usize {
        let [left, top, right, bottom] = self.request.bounds.map(|edge| edge as usize);
        (right - left) * (bottom - top) + self.texels.len() * 2
    }

    /// `bitmap` and `clip` must have the lengths that were admitted.
    pub(in crate::engine::script) fn paint(&self, bitmap: &mut [u8], clip: Option<&[u8]>) {
        let source = Texels {
            pixels: &self.texels,
            size: [self.request.source_width, self.request.source_height],
            kept: self.kept,
        };
        if !blit::paint(&self.request, bitmap, source, clip, self.operator) {
            scalar::paint(&self.request, bitmap, source, clip, self.operator);
        }
    }
}

/// The part of the source that the draw can sample: the source rectangle and the neighbours that
/// filtering reads.
fn reachable(request: &Request) -> [u32; 4] {
    const NEIGHBOURS: f64 = 2.0;
    /// Beyond this, rounding could move a sample by more than the neighbours.
    const EXACT: f64 = 1_048_576.0;
    let size = [request.source_width, request.source_height];
    let ordinary = |value: &f64| value.abs() <= EXACT;
    if !(request.source.iter().all(ordinary) && request.destination.iter().all(ordinary)) {
        return [0, 0, size[0], size[1]];
    }
    let edge = |value: f64, axis: usize| value.clamp(0.0, f64::from(size[axis])) as u32;
    let [x, y, width, height] = request.source;
    let left = edge((x - NEIGHBOURS).floor(), 0);
    let top = edge((y - NEIGHBOURS).floor(), 1);
    let right = edge((x + width + NEIGHBOURS).ceil(), 0);
    let bottom = edge((y + height + NEIGHBOURS).ceil(), 1);
    [left, top, right, bottom]
}

#[cfg(test)]
fn render(
    request: &Request,
    destination: &[u8],
    source: &[u8],
    clip: Option<&[u8]>,
) -> Option<Vec<u8>> {
    let lengths = (destination.len(), clip.map(<[u8]>::len));
    let draw = Draw::admit(request.clone(), source, lengths.0, lengths.1)?;
    let mut output = destination.to_vec();
    draw.paint(&mut output, clip);
    Some(output)
}

#[cfg(test)]
mod tests;
