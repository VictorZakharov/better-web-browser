//! Move the existing Canvas binary clip scanline contract off the JS pixel loop.
//! Retain f64 coordinates, center-sample winding, implicit subpath closure and
//! intersection with the previous immutable packed mask. This is not a claim
//! of antialiased clip coverage; it preserves the browser's current model.
use super::*;
use serde::Deserialize;

/// Edge tests plus pixel visits. Each scanline tests every edge once and then
/// walks its pixels, so the cost is rows * edges + pixels, not their product.
/// The point and pixel limits keep even the largest canvas below this.
const MAX_WORK: u64 = 150_000_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    width: u32,
    height: u32,
    bounds: [u32; 4],
    rule: String,
    parts: Vec<Vec<[f64; 2]>>,
}

pub(super) fn paint(args: &[JsValue]) -> JsValue {
    let Some(JsValue::String(encoded)) = args.get(1) else {
        return JsValue::Null;
    };
    // Room for the most points a path can have.
    if encoded.len() > 4 * 1024 * 1024 {
        return JsValue::Null;
    }
    let previous = match args.get(2) {
        Some(JsValue::Null) => None,
        Some(value) => match value.as_bytes() {
            Some(bytes) => Some(bytes),
            None => return JsValue::Null,
        },
        None => return JsValue::Null,
    };
    serde_json::from_str::<Request>(encoded)
        .ok()
        .and_then(|request| rasterize(&request, previous))
        .map_or(JsValue::Null, JsValue::Bytes)
}

fn rasterize(request: &Request, previous: Option<&[u8]>) -> Option<Vec<u8>> {
    if !is_admitted(request, previous) {
        return None;
    }
    let [left, top, right, bottom] = request.bounds;
    let edges = edges(&request.parts)?;
    let (rows, columns) = (u64::from(bottom - top), u64::from(right - left));
    if rows * (edges.len() as u64 + columns) > MAX_WORK {
        return None;
    }
    let pixels = request.width as usize * request.height as usize;
    let mut output = vec![0; pixels.div_ceil(8)];
    let mut intersections = Vec::with_capacity(edges.len());
    for y in top..bottom {
        intersect(&edges, f64::from(y) + 0.5, &mut intersections);
        fill_row(request, y, &intersections, previous, &mut output);
    }
    Some(output)
}

fn is_admitted(request: &Request, previous: Option<&[u8]>) -> bool {
    let pixels = u64::from(request.width) * u64::from(request.height);
    let [left, top, right, bottom] = request.bounds;
    let inside =
        left <= right && top <= bottom && right <= request.width && bottom <= request.height;
    inside
        && pixels != 0
        && pixels <= MAX_CANVAS_PIXELS as u64
        && request.width <= 16384
        && request.height <= 16384
        && previous.is_none_or(|bits| bits.len() == (pixels as usize).div_ceil(8))
        && request.parts.len() <= super::path::MAX_POINTS
        && matches!(request.rule.as_str(), "nonzero" | "evenodd")
}

type Point = [f64; 2];

fn edges(parts: &[Vec<Point>]) -> Option<Vec<(Point, Point)>> {
    let mut edges = Vec::new();
    let mut points = 0;
    for part in parts {
        points += part.len();
        if points > super::path::MAX_POINTS || part.iter().flatten().any(|value| !value.is_finite())
        {
            return None;
        }
        if part.len() < 2 {
            continue;
        }
        edges.extend(part.windows(2).map(|pair| (pair[0], pair[1])));
        edges.push((*part.last()?, part[0]));
    }
    Some(edges)
}

/// The sorted crossings of one scanline, each with its winding direction.
fn intersect(edges: &[(Point, Point)], sample_y: f64, intersections: &mut Vec<(f64, i32)>) {
    intersections.clear();
    for ([x0, y0], [x1, y1]) in edges {
        if (*y0 <= sample_y && *y1 > sample_y) || (*y1 <= sample_y && *y0 > sample_y) {
            intersections.push((
                x0 + (sample_y - y0) * (x1 - x0) / (y1 - y0),
                if y1 > y0 { 1_i32 } else { -1 },
            ));
        }
    }
    intersections.sort_by(|a, b| a.0.total_cmp(&b.0));
}

fn fill_row(
    request: &Request,
    y: u32,
    intersections: &[(f64, i32)],
    previous: Option<&[u8]>,
    output: &mut [u8],
) {
    let [left, _, right, _] = request.bounds;
    let even_odd = request.rule == "evenodd";
    let mut edge = 0;
    let mut winding = 0;
    for x in left..right {
        while edge < intersections.len() && intersections[edge].0 <= f64::from(x) + 0.5 {
            winding += intersections[edge].1;
            edge += 1;
        }
        let covered = if even_odd {
            edge % 2 != 0
        } else {
            winding != 0
        };
        let index = y as usize * request.width as usize + x as usize;
        if covered && previous.is_none_or(|bits| bits[index / 8] & (1 << (index % 8)) != 0) {
            output[index / 8] |= 1 << (index % 8);
        }
    }
}

#[cfg(test)]
mod tests;
