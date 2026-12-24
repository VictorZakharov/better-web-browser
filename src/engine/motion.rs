//! `transform` and `opacity` effects described once, so that the browser process can sample them
//! at every display refresh while the renderer is busy with script or layout.
//!
//! The renderer resolves lengths against the element's reference box, which leaves plain numbers
//! here. Both processes read `clock::micros`, so a sample needs no message between them.
//! https://www.w3.org/TR/web-animations-1/#animation-effects
use super::affine::Affine2D;
use std::sync::Arc;

pub mod clock;
mod timing;
pub use timing::{Direction, Easing, Sampled, Timing};

/// Keyframes admitted per track, matching the stylesheet keyframe bound.
pub const MAX_FRAMES: usize = 256;
/// Transform functions admitted per keyframe.
pub const MAX_FUNCTIONS: usize = 16;
/// `translate`, `rotate`, `scale` and `transform`.
pub const MAX_PARTS: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub struct Frame<T> {
    pub offset: f64,
    /// Applies from this keyframe to the next one.
    pub easing: Easing,
    pub value: T,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track<T> {
    pub timing: Timing,
    /// At least two frames in ascending order; the first is at 0 and the last at 1.
    pub frames: Vec<Frame<T>>,
}

impl<T> Track<T> {
    pub fn is_valid(&self, value: impl Fn(&T) -> bool) -> bool {
        self.timing.is_valid()
            && (2..=MAX_FRAMES).contains(&self.frames.len())
            && self.frames[0].offset == 0.0
            && self.frames.last().is_some_and(|frame| frame.offset == 1.0)
            && self
                .frames
                .windows(2)
                .all(|pair| pair[0].offset <= pair[1].offset)
            && self
                .frames
                .iter()
                .all(|frame| frame.easing.is_valid() && value(&frame.value))
    }

    /// The keyframes around the sampled progress and the eased position between them.
    fn segment(&self, progress: f64) -> (&T, &T, f64) {
        let last = self.frames.len() - 1;
        let end = self.frames[1..last]
            .iter()
            .position(|frame| progress <= frame.offset)
            .map_or(last, |index| index + 1);
        let (start, end) = (&self.frames[end - 1], &self.frames[end]);
        let span = end.offset - start.offset;
        let position = if span == 0.0 {
            1.0
        } else {
            (progress - start.offset) / span
        };
        (&start.value, &end.value, start.easing.at(position))
    }
}

pub type OpacityTrack = Track<f32>;

impl OpacityTrack {
    /// The group opacity, or `None` when the effect does not apply yet.
    pub fn sample(&self, now: i64) -> Option<f32> {
        let progress = self.timing.sample(now).progress?;
        let (from, to, position) = self.segment(progress);
        let value = f64::from(*from) + (f64::from(*to) - f64::from(*from)) * position;
        Some((value as f32).clamp(0.0, 1.0))
    }
}

/// One 2D transform function with its lengths resolved to CSS pixels and its angles to radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Function {
    Translate([f64; 2]),
    Scale([f64; 2]),
    Rotate(f64),
    Skew([f64; 2]),
}

impl Function {
    pub fn is_finite(self) -> bool {
        match self {
            Self::Translate(value) | Self::Scale(value) | Self::Skew(value) => {
                value.iter().all(|value| value.is_finite())
            }
            Self::Rotate(value) => value.is_finite(),
        }
    }

    fn identity(self) -> Self {
        match self {
            Self::Translate(_) => Self::Translate([0.0; 2]),
            Self::Scale(_) => Self::Scale([1.0; 2]),
            Self::Rotate(_) => Self::Rotate(0.0),
            Self::Skew(_) => Self::Skew([0.0; 2]),
        }
    }

    fn mix(self, to: Self, position: f64) -> Option<Self> {
        let one = |a: f64, b: f64| a + (b - a) * position;
        let two = |a: [f64; 2], b: [f64; 2]| [one(a[0], b[0]), one(a[1], b[1])];
        Some(match (self, to) {
            (Self::Translate(a), Self::Translate(b)) => Self::Translate(two(a, b)),
            (Self::Scale(a), Self::Scale(b)) => Self::Scale(two(a, b)),
            (Self::Rotate(a), Self::Rotate(b)) => Self::Rotate(one(a, b)),
            (Self::Skew(a), Self::Skew(b)) => Self::Skew(two(a, b)),
            _ => return None,
        })
    }

    pub fn matrix(self) -> Affine2D {
        match self {
            Self::Translate([x, y]) => Affine2D::translate(x, y),
            Self::Scale([x, y]) => Affine2D([x, 0.0, 0.0, y, 0.0, 0.0]),
            Self::Rotate(angle) => {
                let (sin, cos) = angle.sin_cos();
                Affine2D([cos, sin, -sin, cos, 0.0, 0.0])
            }
            Self::Skew([x, y]) => Affine2D([1.0, y.tan(), x.tan(), 1.0, 0.0, 0.0]),
        }
    }
}

pub type TransformTrack = Track<Vec<Function>>;

impl TransformTrack {
    /// Whether every pair of adjacent keyframes interpolates function by function, with the
    /// shorter list padded by identities. Other pairs need matrix decomposition, which stays in
    /// the renderer. https://www.w3.org/TR/css-transforms-1/#interpolation-of-transforms
    pub fn is_interpolable(&self) -> bool {
        self.frames.windows(2).all(|pair| {
            pair[0]
                .value
                .iter()
                .zip(&pair[1].value)
                .all(|(from, to)| from.mix(*to, 0.0).is_some())
        })
    }

    fn sample(&self, now: i64) -> Option<Affine2D> {
        let progress = self.timing.sample(now).progress?;
        let (from, to, position) = self.segment(progress);
        let functions = (0..from.len().max(to.len())).map(|index| {
            let a = from.get(index).copied();
            let b = to.get(index).copied();
            let a = a.or(b.map(Function::identity))?;
            a.mix(b.unwrap_or(a.identity()), position)
        });
        functions
            .into_iter()
            .try_fold(Affine2D::IDENTITY, |matrix, function| {
                Some(matrix.then_local(function?.matrix()))
            })
    }
}

/// One of the properties that make up an element's transform, in their fixed order.
#[derive(Clone, Debug, PartialEq)]
pub struct TransformPart {
    /// The value while `track` does not apply, and always when there is no track.
    pub rest: Affine2D,
    pub track: Option<TransformTrack>,
}

/// An element's whole transform when at least one of its properties animates.
#[derive(Clone, Debug, PartialEq)]
pub struct TransformMotion {
    /// The transform origin in the coordinates of the enclosing paint group.
    pub origin: [f64; 2],
    pub parts: Arc<[TransformPart]>,
}

impl TransformMotion {
    pub fn is_valid(&self) -> bool {
        (1..=MAX_PARTS).contains(&self.parts.len())
            && self.origin.iter().all(|value| value.is_finite())
            && self.parts.iter().all(|part| {
                part.rest.is_finite()
                    && part.track.as_ref().is_none_or(|track| {
                        track.is_valid(|functions| {
                            functions.len() <= MAX_FUNCTIONS
                                && functions.iter().all(|function| function.is_finite())
                        }) && track.is_interpolable()
                    })
            })
    }

    pub fn sample(&self, now: i64) -> Affine2D {
        let [x, y] = self.origin;
        self.parts
            .iter()
            .fold(Affine2D::translate(x, y), |matrix, part| {
                let track = part.track.as_ref();
                let own = track
                    .and_then(|track| track.sample(now))
                    .unwrap_or(part.rest);
                matrix.then_local(own)
            })
            .then_local(Affine2D::translate(-x, -y))
    }

    /// Whether a later sample can differ from the one at `now`.
    pub fn is_running(&self, now: i64) -> bool {
        self.parts
            .iter()
            .filter_map(|part| part.track.as_ref())
            .any(|track| track.timing.sample(now).running)
    }

    /// Moves the paint group this belongs to.
    pub fn translate(&mut self, x: f64, y: f64) {
        self.origin[0] += x;
        self.origin[1] += y;
    }
}

#[cfg(test)]
mod tests;
