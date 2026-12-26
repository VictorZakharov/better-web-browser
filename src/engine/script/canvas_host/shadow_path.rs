//! Rasterize a solid or gradient path and its shadow in one owned transaction. Geometry
//! remains tiny-skia's existing validated coverage; no full source bitmap
//! crosses the JS/native bridge merely to paint a small shadowed stroke.

use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
struct Region {
    width: u32,
    height: u32,
    left: u32,
    top: u32,
}

pub(super) fn paint(args: &[JsValue]) -> JsValue {
    render(args).map_or(JsValue::Null, JsValue::Bytes)
}

fn render(args: &[JsValue]) -> Option<Vec<u8>> {
    let mut output = args.get(1)?.as_bytes()?.to_vec();
    render_in(args, &mut output, true)?;
    Some(output)
}

pub(super) fn paint_owned(args: &mut [JsValue]) -> JsValue {
    let Some(mut output) = super::owned_pixels::take(args, 1) else {
        return JsValue::Null;
    };
    // This allocation was copied from V8 by the bridge. It is not an author's
    // ArrayBuffer, even if the author passed the same view for destination/clip.
    render_in(args, &mut output, true).map_or(JsValue::Null, |()| JsValue::Bytes(output))
}

/// Paints straight into the canvas bitmap, whose bytes `args` leaves out.
pub(super) fn paint_in(args: &[JsValue], bitmap: &mut [u8]) -> Option<()> {
    render_in(args, bitmap, false)
}

/// Whether painting this shadow can only fail for the path.
pub(super) fn is_certain(args: &[JsValue]) -> bool {
    let number = |index| args.get(index).and_then(JsValue::as_number);
    let Some(JsValue::String(request)) = args.get(2) else {
        return false;
    };
    let (Some(blur), Some(x), Some(y)) = (number(7), number(8), number(9)) else {
        return false;
    };
    request.len() <= 1024 * 1024
        && serde_json::from_str::<Region>(request).is_ok_and(|region| {
            super::shadow::fits([region.width, region.height], blur, [x, y])
                && match args.get(13) {
                    Some(JsValue::String(gradient)) => {
                        super::gradient_mask::admits_source(gradient, region.bounds())
                    }
                    _ => true,
                }
        })
}

impl Region {
    fn bounds(&self) -> [u32; 4] {
        [self.left, self.top, self.width, self.height]
    }
}

/// The shape in one colour on transparent pixels.
fn solid_source(
    channels: &[JsValue],
    opacity: f64,
    mask: &super::coverage_storage::Coverage,
) -> Option<Vec<u8>> {
    if channels.len() != 4 {
        return None;
    }
    let mut color = [0.0; 4];
    for (output, input) in color.iter_mut().zip(channels) {
        *output = input.as_number()?;
        if !output.is_finite() || !(0.0..=255.0).contains(output) {
            return None;
        }
    }
    let mut source = vec![0; mask.len() * 4];
    mask.runs(|start, coverage| {
        for (pixel, coverage) in source[start * 4..(start + coverage.len()) * 4]
            .chunks_exact_mut(4)
            .zip(coverage)
        {
            if *coverage != 0 {
                super::solid_mask::source_over(
                    pixel,
                    color,
                    opacity * (f64::from(*coverage) / 255.0),
                );
            }
        }
    });
    Some(source)
}

fn render_in(args: &[JsValue], destination: &mut [u8], everywhere: bool) -> Option<()> {
    let JsValue::String(request) = args.get(2)? else {
        return None;
    };
    if request.len() > 1024 * 1024 {
        return None;
    }
    let region = admitted_region(args, request, destination.len())?;
    let source = source_pixels(args, request, &region)?;
    // The final drawing clip is intentionally applied only after generating
    // coverage and shadow, exactly as the ordinary source-layer path does.
    super::source_layer::render_region_in(
        args,
        &super::shadow::Layer {
            bounds: [
                region.left,
                region.top,
                region.left + region.width,
                region.top + region.height,
            ],
            pixels: source,
        },
        destination,
        everywhere,
    )
}

/// The painted region, when it lies inside the canvas whose bitmap has `bytes` bytes.
fn admitted_region(args: &[JsValue], request: &str, bytes: usize) -> Option<Region> {
    let region: Region = serde_json::from_str(request).ok()?;
    let width = super::source_layer::dimension(args.get(5)?)?;
    let height = super::source_layer::dimension(args.get(6)?)?;
    let pixels = (width as usize).checked_mul(height as usize)?;
    let fits = pixels <= MAX_CANVAS_PIXELS
        && bytes == pixels.checked_mul(4)?
        && region.width != 0
        && region.height != 0
        && region.left.checked_add(region.width)? <= width
        && region.top.checked_add(region.height)? <= height;
    fits.then_some(region)
}

/// The filled or stroked shape in its paint, on transparent pixels of the region's size.
fn source_pixels(args: &[JsValue], request: &str, region: &Region) -> Option<Vec<u8>> {
    let JsValue::String(kind) = args.get(12)? else {
        return None;
    };
    let opacity = args.get(14)?.as_number()?;
    if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
        return None;
    }
    let mask = match kind.as_str() {
        "fill" => super::fill::coverage_from_source(request)?,
        "stroke" => super::path::coverage_from_source(request)?,
        _ => return None,
    };
    if mask.len() != region.width as usize * region.height as usize {
        return None;
    }
    match args.get(13)? {
        JsValue::Array(channels) => solid_source(channels, opacity, &mask),
        // A gradient's request carries its own opacity.
        JsValue::String(gradient) => {
            super::gradient_mask::paint_source(gradient, region.bounds(), mask)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod owned_tests;
