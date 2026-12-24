//! The Gaussian blur of a rounded rectangle, computed from its shape instead of filtering pixels.
//
// A Gaussian is separable and its integral is the error function, so a rectangle's blur is the
// product of one profile per axis. Rounded corners are cut into strips across, each a rectangle
// of its own width, and the strips' blurs add up. The cost per pixel then depends on the corner
// radius relative to the blur, not on the size of the blur: a page-sized vignette with a 120-pixel
// blur, laid out again at every window size, took 200 ms to filter.
use super::super::RectF;

/// Strip profiles kept at once. Only a barely blurred box with very large corners needs more,
/// where a filter's kernel is small.
const MAX_PROFILE_VALUES: usize = 2 * 1024 * 1024;
/// A pixel holds the shape's average over its square, whose variance adds to the blur's.
const PIXEL_VARIANCE: f32 = 1.0 / 12.0;

/// One or, at the same distance from the top and the bottom, two strips of equal width.
struct Strip {
    /// Distances of its edges from the top or bottom of the shape.
    near: f32,
    far: f32,
    profile: Vec<f32>,
}

pub(super) struct RoundedBlur {
    top: f32,
    bottom: f32,
    corner: f32,
    sigma: f32,
    /// Across the part between the corners.
    straight: Vec<f32>,
    strips: Vec<Strip>,
    weights: Vec<f32>,
}

impl RoundedBlur {
    /// Prepares rows of `width` pixels. `None` when filtering pixels is the better way.
    pub(super) fn new(shape: RectF, radius: f32, sigma: f32, width: usize) -> Option<Self> {
        let corner = radius
            .max(0.0)
            .min(shape.width / 2.0)
            .min(shape.height / 2.0);
        let sigma = (sigma * sigma + PIXEL_VARIANCE).sqrt();
        // Equal steps around the arc, so neither coordinate of its edge moves far in one strip.
        let count = if corner > 0.0 {
            (std::f32::consts::PI * corner / sigma).ceil().max(4.0) as usize
        } else {
            0
        };
        if count.checked_add(1)?.checked_mul(width)? > MAX_PROFILE_VALUES {
            return None;
        }
        let profile = |inset: f32| {
            (0..width)
                .map(|x| {
                    mass(
                        x as f32 + 0.5,
                        shape.x + inset,
                        shape.x + shape.width - inset,
                        sigma,
                    )
                })
                .collect::<Vec<_>>()
        };
        let angle = |step: f32| (step / count as f32 * std::f32::consts::FRAC_PI_2).sin_cos();
        let strips = (0..count)
            .map(|index| Strip {
                near: corner * (1.0 - angle(index as f32).1),
                far: corner * (1.0 - angle(index as f32 + 1.0).1),
                profile: profile(corner * (1.0 - angle(index as f32 + 0.5).0)),
            })
            .collect::<Vec<_>>();
        Some(Self {
            top: shape.y,
            bottom: shape.y + shape.height.max(0.0),
            corner,
            sigma,
            straight: profile(0.0),
            weights: vec![f32::NAN; strips.len() + 1],
            strips,
        })
    }

    /// Writes the blurred coverage of pixel row `y`. Returns `false`, leaving `row` as it is,
    /// when it equals the row written before, as between the blurred ends of a tall box.
    pub(super) fn row(&mut self, y: usize, row: &mut [f32]) -> bool {
        let y = y as f32 + 0.5;
        let straight = mass(
            y,
            self.top + self.corner,
            self.bottom - self.corner,
            self.sigma,
        );
        let mut changed = replace(&mut self.weights[0], straight);
        for (weight, strip) in self.weights[1..].iter_mut().zip(&self.strips) {
            let value = mass(y, self.top + strip.near, self.top + strip.far, self.sigma)
                + mass(
                    y,
                    self.bottom - strip.far,
                    self.bottom - strip.near,
                    self.sigma,
                );
            changed |= replace(weight, value);
        }
        if !changed {
            return false;
        }
        for (value, profile) in row.iter_mut().zip(&self.straight) {
            *value = profile * straight;
        }
        for (weight, strip) in self.weights[1..].iter().zip(&self.strips) {
            if *weight > 0.0 {
                for (value, profile) in row.iter_mut().zip(&strip.profile) {
                    *value += profile * weight;
                }
            }
        }
        true
    }
}

fn replace(slot: &mut f32, value: f32) -> bool {
    std::mem::replace(slot, value) != value
}

/// How much of a Gaussian around `at` lies between `from` and `to`.
fn mass(at: f32, from: f32, to: f32, sigma: f32) -> f32 {
    if to <= from {
        return 0.0;
    }
    let scale = std::f32::consts::FRAC_1_SQRT_2 / sigma;
    ((erf((to - at) * scale) - erf((from - at) * scale)) / 2.0).max(0.0)
}

/// Abramowitz and Stegun, Handbook of Mathematical Functions, 7.1.26: within 1.5e-7.
fn erf(x: f32) -> f32 {
    let magnitude = x.abs();
    // The nearest `f32` is one from here on.
    if magnitude >= 4.0 {
        return x.signum();
    }
    let t = 1.0 / (1.0 + 0.327_591_1 * magnitude);
    let polynomial = [
        1.061_405_4,
        -1.453_152,
        1.421_413_8,
        -0.284_496_74,
        0.254_829_6,
    ]
    .into_iter()
    .fold(0.0, |sum: f32, term| sum * t + term)
        * t;
    (1.0 - polynomial * (-magnitude * magnitude).exp()).copysign(x)
}
