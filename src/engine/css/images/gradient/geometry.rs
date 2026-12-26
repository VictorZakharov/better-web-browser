//! Gradient line construction and color-stop fixup (CSS Images 3 §3.4).
use super::*;

#[derive(Debug, Clone, PartialEq)]
pub enum Geometry {
    Solid(Color),
    Linear {
        start: [f32; 2],
        end: [f32; 2],
    },
    Radial {
        center: [f32; 2],
        radii: [f32; 2],
        start_radius: f32,
        end_radius: f32,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedGradient {
    pub geometry: Geometry,
    pub stops: Vec<(f32, Color)>,
    pub repeating: bool,
}

impl ResolvedGradient {
    fn solid(color: Color) -> Self {
        Self {
            geometry: Geometry::Solid(color),
            stops: vec![],
            repeating: false,
        }
    }
}

/// The positions of the first and last stop, as fractions of the gradient line.
#[derive(Clone, Copy)]
struct StopRange {
    first: f32,
    last: f32,
    span: f32,
}

/// The geometry of a shape before its ends move to the first and last stop.
struct Line {
    geometry: Geometry,
    length: f32,
    flat_radial: bool,
}

impl Gradient {
    pub(crate) fn resolve(
        &self,
        width: f32,
        height: f32,
        font: f32,
        scale: f32,
        current: Color,
    ) -> Option<ResolvedGradient> {
        let is_usable = |size: f32| size.is_finite() && size > 0.0;
        if !is_usable(width) || !is_usable(height) {
            return None;
        }
        let line = self.shape.line([width, height], font, scale)?;
        let basis = line.length;
        if !is_usable(basis) {
            return None;
        }
        let positions = self.stop_positions(basis, font, scale)?;
        let first = positions[0]? / basis;
        let last = positions[positions.len() - 1]? / basis;
        let span = last - first;
        let range = StopRange { first, last, span };
        if self.repeating && (line.flat_radial || span * basis < 0.25) {
            let average = average_color(&self.stops, &positions, current);
            return Some(ResolvedGradient::solid(average));
        }
        if line.flat_radial {
            let color = self.stops.last()?.color.unwrap_or(current);
            return Some(ResolvedGradient::solid(color));
        }
        let mut geometry = line.geometry;
        let mut stops = self.stop_offsets(positions, basis, range, current);
        match &mut geometry {
            Geometry::Linear { start, end } => range.move_ends(start, end),
            Geometry::Radial { .. } => {
                range.clip_radial(self.repeating, &mut geometry, &mut stops)?
            }
            Geometry::Solid(_) => {}
        }
        Some(ResolvedGradient {
            geometry,
            stops: transparent_stops_take_neighbour_rgb(stops),
            repeating: self.repeating,
        })
    }

    /// The position of every stop on a line of the length `basis`. All of them are `Some`.
    fn stop_positions(&self, basis: f32, font: f32, scale: f32) -> Option<Vec<Option<f32>>> {
        let resolve = |position: &Length| {
            zoom::length(position, scale)
                .resolve(basis, font)
                .filter(|v| v.is_finite())
        };
        let mut positions = self
            .stops
            .iter()
            .map(|stop| {
                let position = stop.position.as_ref().map(resolve);
                position.map_or(Some(None), |position| position.map(Some))
            })
            .collect::<Option<Vec<_>>>()?;
        positions[0] = Some(positions[0].unwrap_or(0.0));
        let last = positions.len() - 1;
        positions[last] = Some(positions[last].unwrap_or(basis));
        let mut previous = f32::NEG_INFINITY;
        for position in positions.iter_mut().flatten() {
            if !position.is_finite() {
                return None;
            }
            *position = position.max(previous);
            previous = *position;
        }
        space_omitted_positions(&mut positions)?;
        Some(positions)
    }

    fn stop_offsets(
        &self,
        positions: Vec<Option<f32>>,
        basis: f32,
        range: StopRange,
        current: Color,
    ) -> Vec<(f32, Color)> {
        self.stops
            .iter()
            .zip(positions)
            .map(|(stop, position)| {
                let offset = if range.span > 0.0 {
                    (position.unwrap() / basis - range.first) / range.span
                } else {
                    position.unwrap() / basis
                };
                (offset, stop.color.unwrap_or(current))
            })
            .collect()
    }
}

/// Spaces the stops without a position evenly between their neighbours.
fn space_omitted_positions(positions: &mut [Option<f32>]) -> Option<()> {
    let last = positions.len() - 1;
    let mut start = 0;
    while start < last {
        let end = (start + 1..=last).find(|i| positions[*i].is_some())?;
        let left = positions[start]?;
        let right = positions[end]?;
        for (offset, position) in positions[start + 1..end].iter_mut().enumerate() {
            *position = Some(left + (right - left) * (offset + 1) as f32 / (end - start) as f32);
        }
        start = end;
    }
    Some(())
}

impl Shape {
    fn line(&self, [width, height]: [f32; 2], font: f32, scale: f32) -> Option<Line> {
        match self {
            Self::Linear(direction) => {
                let (dx, dy) = direction.unit_vector(width, height);
                let line = (width * dx).abs() + (height * dy).abs();
                let center = [width / 2.0, height / 2.0];
                Some(Line {
                    geometry: Geometry::Linear {
                        start: [center[0] - dx * line / 2.0, center[1] - dy * line / 2.0],
                        end: [center[0] + dx * line / 2.0, center[1] + dy * line / 2.0],
                    },
                    length: line,
                    flat_radial: false,
                })
            }
            Self::Radial {
                circle,
                center,
                size,
            } => {
                let center = [
                    zoom::length(&center[0], scale).resolve(width, font)?,
                    zoom::length(&center[1], scale).resolve(height, font)?,
                ];
                let (radii, flat_radial) =
                    size.resolve([width, height], center, font, scale, *circle)?;
                Some(Line {
                    geometry: Geometry::Radial {
                        center,
                        radii,
                        start_radius: 0.0,
                        end_radius: 1.0,
                    },
                    length: radii[0],
                    flat_radial,
                })
            }
        }
    }
}

impl Direction {
    fn unit_vector(&self, width: f32, height: f32) -> (f32, f32) {
        match self {
            Self::Angle(degrees) => {
                let rad = degrees.to_radians();
                (rad.sin(), -rad.cos())
            }
            Self::Corner { x, y } => {
                let (dx, dy) = if *x == 0.0 || *y == 0.0 {
                    (*x, *y)
                } else {
                    (*x * height, *y * width)
                };
                let norm = dx.hypot(dy);
                (dx / norm, dy / norm)
            }
        }
    }
}

impl StopRange {
    fn move_ends(self, start: &mut [f32; 2], end: &mut [f32; 2]) {
        if self.span > 0.0 {
            let delta = [end[0] - start[0], end[1] - start[1]];
            *end = [
                start[0] + delta[0] * self.last,
                start[1] + delta[1] * self.last,
            ];
            *start = [
                start[0] + delta[0] * self.first,
                start[1] + delta[1] * self.first,
            ];
        }
    }

    fn clip_radial(
        self,
        repeating: bool,
        geometry: &mut Geometry,
        stops: &mut Vec<(f32, Color)>,
    ) -> Option<()> {
        let Geometry::Radial {
            start_radius,
            end_radius,
            ..
        } = geometry
        else {
            return Some(());
        };
        let Self { first, last, span } = self;
        if repeating {
            *start_radius = first.rem_euclid(span);
            *end_radius = *start_radius + span;
        } else if last <= 0.0 {
            *geometry = Geometry::Solid(stops.last()?.1);
            stops.clear();
        } else if first >= 0.0 && span > 0.0 {
            *start_radius = first;
            *end_radius = last;
        } else {
            // Negative radial stops contribute to the center color, but negative
            // radii do not exist. Clip that prefix with premultiplied interpolation.
            let zero = if span > 0.0 { -first / span } else { 0.0 };
            let center = color_at(stops, zero);
            stops.retain(|(offset, _)| *offset > zero);
            for (offset, _) in stops.iter_mut() {
                *offset = (first + *offset * span) / last;
            }
            stops.insert(0, (0.0, center));
            *start_radius = 0.0;
            *end_radius = last;
        }
        Some(())
    }
}

/// Gradients interpolate in premultiplied space (css-images-3 §3.5.2), so a fully
/// transparent stop has no hue of its own. Painters blend straight colors, so give such a
/// stop its neighbours' RGB: `white → #0000` then fades white instead of through grey.
fn transparent_stops_take_neighbour_rgb(stops: Vec<(f32, Color)>) -> Vec<(f32, Color)> {
    let opaque = |index: Option<usize>| {
        index
            .and_then(|index| stops.get(index))
            .map(|stop| stop.1)
            .filter(|color| color.alpha != 0)
    };
    let clear = |color: Color| Color { alpha: 0, ..color };
    let mut adjusted = Vec::with_capacity(stops.len() + 2);
    for (index, &(offset, color)) in stops.iter().enumerate() {
        if color.alpha != 0 {
            adjusted.push((offset, color));
            continue;
        }
        match (opaque(index.checked_sub(1)), opaque(Some(index + 1))) {
            (Some(before), Some(after)) => {
                adjusted.push((offset, clear(before)));
                if clear(before) != clear(after) {
                    adjusted.push((offset, clear(after)));
                }
            }
            (Some(neighbour), None) | (None, Some(neighbour)) => {
                adjusted.push((offset, clear(neighbour)))
            }
            (None, None) => adjusted.push((offset, color)),
        }
    }
    adjusted
}
fn color_at(stops: &[(f32, Color)], offset: f32) -> Color {
    let Some(index) = stops.iter().position(|(position, _)| *position > offset) else {
        return stops.last().unwrap().1;
    };
    if index == 0 {
        return stops[0].1;
    }
    let (a, left) = stops[index - 1];
    let (b, right) = stops[index];
    mix(left, right, ((offset - a) / (b - a)).clamp(0.0, 1.0))
}

fn mix(left: Color, right: Color, weight: f32) -> Color {
    let alpha = f32::from(left.alpha) * (1.0 - weight) + f32::from(right.alpha) * weight;
    if alpha <= 0.0 {
        return Color::TRANSPARENT;
    }
    let channel = |a: u8, b: u8| {
        ((f32::from(a) * f32::from(left.alpha) * (1.0 - weight)
            + f32::from(b) * f32::from(right.alpha) * weight)
            / alpha)
            .round() as u8
    };
    Color {
        red: channel(left.red, right.red),
        green: channel(left.green, right.green),
        blue: channel(left.blue, right.blue),
        alpha: alpha.round() as u8,
    }
}

fn average_color(stops: &[Stop], positions: &[Option<f32>], current: Color) -> Color {
    let span = positions.last().unwrap().unwrap() - positions[0].unwrap();
    let mut total = [0.0; 4];
    for (index, pair) in stops.windows(2).enumerate() {
        let weight = if span > 0.0 {
            (positions[index + 1].unwrap() - positions[index].unwrap()) / span / 2.0
        } else {
            0.5 / (stops.len() - 1) as f32
        };
        for stop in pair {
            let color = stop.color.unwrap_or(current);
            let alpha = f32::from(color.alpha) / 255.0;
            for (sum, channel) in total.iter_mut().zip([
                f32::from(color.red) * alpha,
                f32::from(color.green) * alpha,
                f32::from(color.blue) * alpha,
                f32::from(color.alpha),
            ]) {
                *sum += channel * weight;
            }
        }
    }
    if total[3] == 0.0 {
        return Color::TRANSPARENT;
    }
    Color {
        red: (total[0] * 255.0 / total[3]).round() as u8,
        green: (total[1] * 255.0 / total[3]).round() as u8,
        blue: (total[2] * 255.0 / total[3]).round() as u8,
        alpha: total[3].round() as u8,
    }
}
