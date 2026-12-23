//! The outline of a path as straight edges in a region's own coordinates.
use super::Region;
use resvg::tiny_skia::{Path, PathSegment, Point};

/// How far a chord may stay from its curve, in pixels.
const FLATNESS: f64 = 1.0 / 64.0;
const MAX_CHORDS: f64 = 1024.0;

pub(super) struct Edge {
    pub top: f64,
    pub bottom: f64,
    /// 1 for an edge that the path follows downwards, -1 for one it follows upwards.
    pub direction: i32,
    start: [f64; 2],
    slope: f64,
}

impl Edge {
    pub fn x(&self, y: f64) -> f64 {
        self.start[0] + (y - self.start[1]) * self.slope
    }
}

/// The edges inside the region's rows, sorted by their upper end. Those left and right of it stay
/// because they decide where its inside is.
pub(super) fn of(path: &Path, region: &Region) -> Vec<Edge> {
    let mut edges = Edges {
        height: f64::from(region.height),
        edges: Vec::with_capacity(path.points().len()),
    };
    let local = |point: Point| {
        [
            f64::from(point.x) - f64::from(region.left),
            f64::from(point.y) - f64::from(region.top),
        ]
    };
    let (mut start, mut at) = ([0.0; 2], [0.0; 2]);
    for segment in path.segments() {
        let from = at;
        match segment {
            // Filling closes every contour.
            PathSegment::MoveTo(point) => {
                edges.push(from, start);
                start = local(point);
                at = start;
            }
            PathSegment::LineTo(point) => {
                at = local(point);
                edges.push(from, at);
            }
            PathSegment::QuadTo(control, point) => {
                let control = local(control);
                at = local(point);
                let chords = (bend(from, control, at) / (4.0 * FLATNESS)).sqrt();
                edges.curve(from, at, chords, |t| {
                    let s = 1.0 - t;
                    mix([from, control, at], [s * s, 2.0 * s * t, t * t])
                });
            }
            PathSegment::CubicTo(first, second, point) => {
                let (first, second) = (local(first), local(second));
                at = local(point);
                let bend = bend(from, first, second).max(bend(first, second, at));
                edges.curve(from, at, (0.75 * bend / FLATNESS).sqrt(), |t| {
                    let s = 1.0 - t;
                    mix(
                        [from, first, second, at],
                        [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t],
                    )
                });
            }
            PathSegment::Close => {
                edges.push(from, start);
                at = start;
            }
        }
    }
    edges.push(at, start);
    let mut edges = edges.edges;
    edges.sort_unstable_by(|a, b| a.top.total_cmp(&b.top));
    edges
}

struct Edges {
    height: f64,
    edges: Vec<Edge>,
}

impl Edges {
    fn curve(&mut self, from: [f64; 2], to: [f64; 2], chords: f64, at: impl Fn(f64) -> [f64; 2]) {
        let chords = chords.ceil().clamp(1.0, MAX_CHORDS) as usize;
        let mut previous = from;
        for chord in 1..chords {
            let next = at(chord as f64 / chords as f64);
            self.push(previous, next);
            previous = next;
        }
        self.push(previous, to);
    }

    fn push(&mut self, from: [f64; 2], to: [f64; 2]) {
        let (direction, start, end) = if from[1] < to[1] {
            (1, from, to)
        } else {
            (-1, to, from)
        };
        let (top, bottom) = (start[1].max(0.0), end[1].min(self.height));
        if top < bottom {
            self.edges.push(Edge {
                top,
                bottom,
                direction,
                start,
                slope: (end[0] - start[0]) / (end[1] - start[1]),
            });
        }
    }
}

fn mix<const N: usize>(points: [[f64; 2]; N], weights: [f64; N]) -> [f64; 2] {
    std::array::from_fn(|axis| {
        std::iter::zip(points, weights)
            .map(|(point, weight)| point[axis] * weight)
            .sum()
    })
}

/// How far the middle of three points is from an even step between the others, twice.
fn bend(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (a[0] - 2.0 * b[0] + c[0]).hypot(a[1] - 2.0 * b[1] + c[1])
}
