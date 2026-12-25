//! The existing Canvas double-coordinate area integration, moved out of the
//! per-pixel JavaScript loop. Do not quantize coordinates through f32 masks.

type Point = [f64; 2];

struct Polygon {
    points: [Point; 12],
    length: usize,
}

impl Polygon {
    fn from_rectangle(points: &[Point; 4]) -> Self {
        let mut polygon = Self {
            points: [[0.0; 2]; 12],
            length: 4,
        };
        polygon.points[..4].copy_from_slice(points);
        polygon
    }

    fn push(&mut self, point: Point) -> Option<()> {
        // Each half-plane adds at most two vertices to a convex polygon.
        // Retain coincident intersection vertices just like the scalar path:
        // four initial vertices plus four pairs need at most twelve slots.
        // Decline an unexpected numerically nonconvex packet rather than
        // panicking or dropping vertices to fabricate a partial painted shape.
        if self.length == self.points.len() {
            return None;
        }
        self.points[self.length] = point;
        self.length += 1;
        Some(())
    }

    fn clipped(&self, axis: usize, boundary: f64, greater: bool) -> Option<Self> {
        let mut output = Self {
            points: [[0.0; 2]; 12],
            length: 0,
        };
        if self.length == 0 {
            return Some(output);
        }
        let inside = |point: Point| {
            if greater {
                point[axis] >= boundary
            } else {
                point[axis] <= boundary
            }
        };
        let mut previous = self.points[self.length - 1];
        let mut previous_inside = inside(previous);
        for &current in &self.points[..self.length] {
            let current_inside = inside(current);
            if current_inside != previous_inside {
                let fraction = (boundary - previous[axis]) / (current[axis] - previous[axis]);
                let mut point = [
                    previous[0] + fraction * (current[0] - previous[0]),
                    previous[1] + fraction * (current[1] - previous[1]),
                ];
                point[axis] = boundary;
                output.push(point)?;
            }
            if current_inside {
                output.push(current)?;
            }
            previous = current;
            previous_inside = current_inside;
        }
        Some(output)
    }
}

/// Tells the pixels well inside or outside a convex quadrilateral from those on its edges, the
/// only ones that need `area`.
pub(super) struct Sides([Side; 4]);

struct Side {
    point: Point,
    /// Unit length, towards the inside.
    normal: Point,
}

impl Sides {
    /// Far more than any rounding of coordinates up to 16384.
    const MARGIN: f64 = 1.0 / 1024.0;

    /// `None` for a shape too thin to have an inside.
    pub(super) fn new(points: &[Point; 4]) -> Option<Self> {
        let edge = |index: usize| {
            let [a, b] = [points[index], points[(index + 1) % 4]];
            [b[0] - a[0], b[1] - a[1]]
        };
        let turn = edge(0)[0] * edge(1)[1] - edge(0)[1] * edge(1)[0];
        let sides = std::array::from_fn(|index| {
            let [x, y] = edge(index);
            let length = x.hypot(y).copysign(turn);
            Side {
                point: points[index],
                normal: [-y / length, x / length],
            }
        });
        let finite = sides
            .iter()
            .all(|side| side.normal.iter().all(|value| value.is_finite()));
        (finite && turn != 0.0).then_some(Self(sides))
    }

    /// The covered area of the pixel at `x`, `y`, if no edge comes near it.
    pub(super) fn whole(&self, x: f64, y: f64) -> Option<f64> {
        let mut inside = true;
        for Side { point, normal } in &self.0 {
            let corner = normal[0] * (x - point[0]) + normal[1] * (y - point[1]);
            if corner + normal[0].max(0.0) + normal[1].max(0.0) < -Self::MARGIN {
                return Some(0.0);
            }
            inside &= corner + normal[0].min(0.0) + normal[1].min(0.0) > Self::MARGIN;
        }
        inside.then_some(1.0)
    }
}

pub(super) fn area(points: &[Point; 4], x: f64, y: f64) -> Option<f64> {
    let polygon = Polygon::from_rectangle(points)
        .clipped(0, x, true)?
        .clipped(0, x + 1.0, false)?
        .clipped(1, y, true)?
        .clipped(1, y + 1.0, false)?;
    let mut twice_area = 0.0;
    for index in 0..polygon.length {
        let a = polygon.points[index];
        let b = polygon.points[(index + 1) % polygon.length];
        // Preserve the scalar evaluation order and local pixel origin. Large
        // absolute coordinates must not cancel a subpixel intersection away.
        twice_area += (a[0] - x) * (b[1] - y) - (a[1] - y) * (b[0] - x);
    }
    Some((twice_area.abs() / 2.0).min(1.0))
}

pub(super) fn polygon([x, y, width, height]: [f64; 4], [a, b, c, d, e, f]: [f64; 6]) -> [Point; 4] {
    [
        [x, y],
        [x + width, y],
        [x + width, y + height],
        [x, y + height],
    ]
    .map(|[x, y]| [a * x + c * y + e, b * x + d * y + f])
}

pub(super) fn bounds(points: &[Point; 4]) -> [f64; 4] {
    let mut bounds = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for [x, y] in points {
        bounds[0] = bounds[0].min(*x);
        bounds[1] = bounds[1].min(*y);
        bounds[2] = bounds[2].max(*x);
        bounds[3] = bounds[3].max(*y);
    }
    bounds
}

#[cfg(test)]
mod tests;
