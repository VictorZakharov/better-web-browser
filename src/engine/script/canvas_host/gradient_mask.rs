//! Gradient source shaders reuse the locked BSD-3-Clause tiny-skia backend.
//! It interpolates straight color before premultiplication; the shared Canvas
//! compositor subsequently applies path coverage, opacity and the destination.

use super::*;
use resvg::tiny_skia::{
    Color, GradientStop, LinearGradient, Point, RadialGradient, Shader, SpreadMode, SweepGradient,
    Transform,
};
use serde::Deserialize;
use std::borrow::Cow;
use std::sync::Arc;

const MAX_REQUEST_BYTES: usize = 64 * 1024;
const MAX_STOPS: usize = 256;
const MAX_SHADER_WORK: usize = 32 * 1024 * 1024;
const MAX_COORDINATE: f64 = 16384.0;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    width: u32,
    height: u32,
    left: i32,
    top: i32,
    transform: [f64; 6],
    kind: Kind,
    geometry: Vec<f64>,
    stops: Vec<Stop>,
    opacity: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Linear,
    Radial,
    Conic,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stop {
    offset: f64,
    channels: [f64; 4],
}

pub(super) fn paint(args: &[JsValue]) -> JsValue {
    let Some(destination) = args.get(2).and_then(JsValue::as_bytes) else {
        return JsValue::Null;
    };
    finish(args, Cow::Borrowed(destination), false)
}

pub(super) fn paint_owned(args: &mut [JsValue]) -> JsValue {
    let Some(destination) = super::owned_pixels::take(args, 2) else {
        return JsValue::Null;
    };
    finish(args, Cow::Owned(destination), false)
}

pub(super) fn paint_path(args: &[JsValue]) -> JsValue {
    let Some(destination) = args.get(2).and_then(JsValue::as_bytes) else {
        return JsValue::Null;
    };
    finish(args, Cow::Borrowed(destination), true)
}

pub(super) fn paint_path_owned(args: &mut [JsValue]) -> JsValue {
    let Some(destination) = super::owned_pixels::take(args, 2) else {
        return JsValue::Null;
    };
    finish(args, Cow::Owned(destination), true)
}

fn finish(args: &[JsValue], destination: Cow<'_, [u8]>, path: bool) -> JsValue {
    let Some(JsValue::String(source)) = args.get(1) else {
        return JsValue::Null;
    };
    if source.len() > MAX_REQUEST_BYTES {
        return JsValue::Null;
    }
    serde_json::from_str::<Request>(source)
        .ok()
        .and_then(|request| {
            let clip = super::raster_clip::Clip::from_args_at_region(
                args,
                if path { 5 } else { 4 },
                [request.width, request.height],
                [request.left, request.top],
            )?;
            let mask = if path {
                super::path_shader::coverage(
                    args,
                    3,
                    [request.width, request.height],
                    [request.left, request.top],
                    destination.len(),
                )?
            } else {
                super::shader_mask::Samples::from_argument(args.get(3))?
            };
            render_clipped(&request, destination, mask, clip.as_ref())
        })
        .map_or(JsValue::Null, JsValue::Bytes)
}

#[cfg(test)]
fn render(request: &Request, destination: &[u8], mask: Option<&[u8]>) -> Option<Vec<u8>> {
    let mask = mask.map_or(
        super::shader_mask::Samples::Full,
        super::shader_mask::Samples::Bytes,
    );
    render_clipped(request, Cow::Borrowed(destination), mask, None)
}

/// Whether painting this gradient through a path can only fail for the path.
pub(super) fn is_certain(args: &[JsValue]) -> bool {
    let Some(JsValue::String(source)) = args.get(1) else {
        return false;
    };
    source.len() <= MAX_REQUEST_BYTES
        && serde_json::from_str::<Request>(source)
            .is_ok_and(|request| admitted_shader(&request).is_some())
}

/// The request of a gradient that paints exactly the region `[left, top, width, height]`.
fn source_request(source: &str, [left, top, width, height]: [u32; 4]) -> Option<Request> {
    let request = (source.len() <= MAX_REQUEST_BYTES)
        .then(|| serde_json::from_str::<Request>(source).ok())??;
    let same = request.width == width
        && request.height == height
        && i64::from(request.left) == i64::from(left)
        && i64::from(request.top) == i64::from(top);
    same.then_some(request)
}

/// Whether `paint_source` can only fail for the mask.
pub(super) fn admits_source(source: &str, region: [u32; 4]) -> bool {
    source_request(source, region).is_some_and(|request| admitted_shader(&request).is_some())
}

/// The gradient through `mask` on transparent pixels, for a layer that is composed afterwards.
pub(super) fn paint_source(
    source: &str,
    region: [u32; 4],
    mask: Arc<super::coverage_storage::Coverage>,
) -> Option<Vec<u8>> {
    let request = source_request(source, region)?;
    let empty = vec![0; mask.len().checked_mul(4)?];
    let mask = super::shader_mask::Samples::Compact(mask);
    render_clipped(&request, Cow::Owned(empty), mask, None)
}

fn admitted_shader(request: &Request) -> Option<Shader<'static>> {
    let pixels = (request.width as usize).checked_mul(request.height as usize)?;
    if pixels == 0
        || pixels > MAX_CANVAS_PIXELS
        || request.width > 16384
        || request.height > 16384
        || pixels.checked_mul(request.stops.len().checked_add(2)?)? > MAX_SHADER_WORK
        || request.left.unsigned_abs() > 16384
        || request.top.unsigned_abs() > 16384
        || !request.opacity.is_finite()
        || !(0.0..=1.0).contains(&request.opacity)
    {
        return None;
    }
    let shader = shader(request)?;
    if request.stops.len() > 1 && matches!(shader, Shader::SolidColor(_)) {
        // Provider near-degenerate shortcuts need not match double geometry.
        // Preserve the scalar implementation rather than silently flatten it.
        return None;
    }
    Some(shader)
}

fn render_clipped(
    request: &Request,
    destination: Cow<'_, [u8]>,
    mask: super::shader_mask::Samples<'_>,
    clip: Option<&super::raster_clip::Clip<'_>>,
) -> Option<Vec<u8>> {
    let shader = admitted_shader(request)?;
    // `render` checks the destination's length against the region.
    super::shader_mask::render(
        request.width,
        request.height,
        shader,
        destination,
        mask,
        request.opacity,
        clip,
    )
}

fn shader(request: &Request) -> Option<Shader<'static>> {
    let expected = match request.kind {
        Kind::Linear => 4,
        Kind::Radial => 6,
        Kind::Conic => 3,
    };
    if request.geometry.len() != expected
        || request.geometry.iter().any(|v| !v.is_finite())
        || request
            .transform
            .iter()
            .any(|v| !v.is_finite() || v.abs() > MAX_COORDINATE)
        || request.stops.is_empty()
        || request.stops.len() > MAX_STOPS
        || request
            .stops
            .windows(2)
            .any(|pair| pair[0].offset > pair[1].offset)
    {
        return None;
    }
    for (index, value) in request.geometry.iter().enumerate() {
        if !(matches!(request.kind, Kind::Conic) && index == 0) && value.abs() > MAX_COORDINATE {
            return None;
        }
    }
    let mut stops = request
        .stops
        .iter()
        .map(|stop| {
            if !stop.offset.is_finite()
                || !(0.0..=1.0).contains(&stop.offset)
                || stop
                    .channels
                    .iter()
                    .any(|v| !v.is_finite() || !(0.0..=255.0).contains(v))
            {
                return None;
            }
            let [r, g, b, a] = stop.channels.map(|v| (v / 255.0) as f32);
            Some(GradientStop::new(
                stop.offset as f32,
                Color::from_rgba(r, g, b, a)?,
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    let [a, b, c, d, e, f] = request.transform.map(|v| v as f32);
    if f64::from(a) * f64::from(d) - f64::from(b) * f64::from(c) == 0.0 {
        return None;
    }
    let transform =
        Transform::from_row(a, b, c, d, e - request.left as f32, f - request.top as f32);
    if !transform.invert()?.is_finite() {
        return None;
    }
    let g = &request.geometry;
    match request.kind {
        Kind::Linear => {
            if g[0] == g[2] && g[1] == g[3] {
                return None;
            }
            LinearGradient::new(
                Point::from_xy(g[0] as f32, g[1] as f32),
                Point::from_xy(g[2] as f32, g[3] as f32),
                stops,
                SpreadMode::Pad,
                transform,
            )
        }
        Kind::Radial => {
            if g[2] < 0.0 || g[5] < 0.0 || (g[0] == g[3] && g[1] == g[4] && g[2] == g[5]) {
                return None;
            }
            // tiny-skia optimizes a single stop to SolidColor before testing
            // the cone. Duplicate it to retain radial geometry outside the cone.
            if stops.len() == 1 {
                stops.push(stops[0]);
            }
            RadialGradient::new(
                Point::from_xy(g[0] as f32, g[1] as f32),
                g[2] as f32,
                Point::from_xy(g[3] as f32, g[4] as f32),
                g[5] as f32,
                stops,
                SpreadMode::Pad,
                transform,
            )
        }
        Kind::Conic => {
            let x = g[1] as f32;
            let y = g[2] as f32;
            let angle = (g[0] % std::f64::consts::TAU).to_degrees() as f32;
            SweepGradient::new(
                Point::from_xy(x, y),
                0.0,
                360.0,
                stops,
                SpreadMode::Pad,
                transform.pre_rotate_at(angle, x, y),
            )
        }
    }
}

#[cfg(test)]
#[path = "gradient_mask/tests.rs"]
mod tests;
