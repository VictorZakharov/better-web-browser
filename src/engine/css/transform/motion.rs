//! Running effects on the transform properties and `opacity`, kept as whole tracks so that the
//! browser process can sample them between the renderer's frames. Values stay typed until layout
//! supplies the reference box for percentages.
use super::*;
use crate::engine::motion::{
    Frame, Function, MAX_FUNCTIONS, OpacityTrack, Timing, Track, TransformPart, TransformTrack,
};

/// In the order the properties compose: https://www.w3.org/TR/css-transforms-2/#ctm
const TRANSFORM_PROPERTIES: [&str; 4] = ["translate", "rotate", "scale", "transform"];

#[derive(Clone, Debug, PartialEq)]
struct Effect<T> {
    track: Arc<Track<T>>,
    /// Transitions outrank `!important` declarations; animations do not.
    /// https://www.w3.org/TR/css-cascade-4/#cascade-sort
    transition: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CompositedEffects {
    transforms: [Option<Effect<TransformList>>; 4],
    opacity: Option<Effect<f32>>,
}

/// One property's effect as script describes it.
pub(crate) struct EffectDescription {
    pub property: String,
    pub transition: bool,
    pub timing: Timing,
    pub frames: Vec<Frame<String>>,
}

impl CompositedEffects {
    /// Adds an effect, or returns false when only the renderer can sample it.
    pub(crate) fn insert(&mut self, effect: EffectDescription) -> bool {
        let EffectDescription {
            property,
            transition,
            timing,
            frames,
        } = effect;
        if property == "opacity" {
            let Some(track) = typed(timing, frames, |value| opacity(&value)) else {
                return false;
            };
            let valid = track.is_valid(|value| value.is_finite());
            if valid {
                self.opacity = Some(Effect {
                    track: Arc::new(track),
                    transition,
                });
            }
            return valid;
        }
        let Some(slot) = TRANSFORM_PROPERTIES
            .iter()
            .position(|name| *name == property)
        else {
            return false;
        };
        let Some(track) = typed(timing, frames, |value| operations(slot, &value)) else {
            return false;
        };
        // The reference box only scales lengths, so any box shows which functions are present.
        let sample = resolve_track(&track, 1.0, 1.0, 16.0);
        let valid = sample.is_some_and(|track| {
            track.is_interpolable() && track.is_valid(|list| list.len() <= MAX_FUNCTIONS)
        });
        if valid {
            self.transforms[slot] = Some(Effect {
                track: Arc::new(track),
                transition,
            });
        }
        valid
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.opacity.is_none() && !self.has_transform()
    }

    pub(crate) fn has_transform(&self) -> bool {
        self.transforms.iter().any(Option::is_some)
    }

    pub(crate) fn opacity(&self) -> Option<&Arc<OpacityTrack>> {
        self.opacity.as_ref().map(|effect| &effect.track)
    }

    /// Drops the animations that an `!important` declaration of `property` overrides.
    pub(in crate::engine::css) fn yield_to_important(&mut self, property: &str) {
        let all = property == "all";
        if (all || property == "opacity")
            && self
                .opacity
                .as_ref()
                .is_some_and(|effect| !effect.transition)
        {
            self.opacity = None;
        }
        for (slot, name) in self.transforms.iter_mut().zip(TRANSFORM_PROPERTIES) {
            if (all || name == property) && slot.as_ref().is_some_and(|effect| !effect.transition) {
                *slot = None;
            }
        }
    }

    pub(in crate::engine::css) fn map_transforms(&mut self, map: impl Fn(&mut TransformList)) {
        for effect in self.transforms.iter_mut().flatten() {
            for frame in &mut Arc::make_mut(&mut effect.track).frames {
                map(&mut frame.value);
            }
        }
    }
}

impl ComputedStyle {
    /// Whether painting needs an opacity group, now or while an effect runs.
    pub(crate) fn has_opacity_group(&self) -> bool {
        self.opacity < 1.0 || self.opacity_track().is_some()
    }

    pub(crate) fn opacity_track(&self) -> Option<&Arc<OpacityTrack>> {
        self.composited.as_ref()?.opacity()
    }

    /// The transform properties over a reference box, when at least one of them animates.
    pub(crate) fn transform_parts(&self, width: f32, height: f32) -> Option<Arc<[TransformPart]>> {
        let effects = self.composited.as_ref()?;
        if !effects.has_transform() {
            return None;
        }
        let single = |operation: Option<Operation>| TransformList(operation.into_iter().collect());
        let rest = [
            single(self.translate.0.as_ref().map(translate)),
            single(self.rotate.0.map(Operation::Rotate)),
            single(self.scale.0.map(Operation::Scale)),
            self.transform.clone(),
        ];
        rest.iter()
            .zip(&effects.transforms)
            .filter(|(rest, effect)| !rest.is_none() || effect.is_some())
            .map(|(rest, effect)| {
                let track = match effect {
                    Some(effect) => {
                        Some(resolve_track(&effect.track, width, height, self.font_size)?)
                    }
                    None => None,
                };
                Some(TransformPart {
                    rest: rest.matrix(width, height, self.font_size),
                    track,
                })
            })
            .collect::<Option<Vec<_>>>()
            .map(Arc::from)
    }
}

fn typed<T>(
    timing: Timing,
    frames: Vec<Frame<String>>,
    parse: impl Fn(String) -> Option<T>,
) -> Option<Track<T>> {
    let frames = frames
        .into_iter()
        .map(|frame| {
            Some(Frame {
                offset: frame.offset,
                easing: frame.easing,
                value: parse(frame.value)?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Track { timing, frames })
}

fn opacity(value: &str) -> Option<f32> {
    use crate::engine::css::value_parser::numbers;
    numbers::number(value)
        .or_else(|| numbers::percentage(value).map(|value| value / 100.0))
        .map(|value| value.clamp(0.0, 1.0))
}

fn translate(value: &[Length; 2]) -> Operation {
    let [x, y] = value.clone();
    Operation::Translate(TranslateOperation { x, y })
}

fn operations(slot: usize, value: &str) -> Option<TransformList> {
    use individual::IndividualTranslate;
    use individual_linear::{IndividualRotate, IndividualScale};
    let operation = match TRANSFORM_PROPERTIES[slot] {
        "translate" => IndividualTranslate::parse(value)?.0.as_ref().map(translate),
        "rotate" => IndividualRotate::parse(value)?.0.map(Operation::Rotate),
        "scale" => IndividualScale::parse(value)?.0.map(Operation::Scale),
        _ => return parse_transform(value),
    };
    Some(TransformList(operation.into_iter().collect()))
}

/// Matrices interpolate by decomposition, which stays in the renderer.
fn resolve_track(
    track: &Track<TransformList>,
    width: f32,
    height: f32,
    font: f32,
) -> Option<TransformTrack> {
    let length = |value: &Length, base: f32| f64::from(value.resolve(base, font).unwrap_or(0.0));
    let function = |operation: &Operation| {
        Some(match operation {
            Operation::Translate(value) => {
                Function::Translate([length(&value.x, width), length(&value.y, height)])
            }
            Operation::Scale(value) => Function::Scale(value.map(f64::from)),
            Operation::Rotate(angle) => Function::Rotate(f64::from(*angle)),
            Operation::Skew(value) => Function::Skew(value.map(f64::from)),
            Operation::Matrix(_) => return None,
        })
    };
    let frames = track
        .frames
        .iter()
        .map(|frame| {
            Some(Frame {
                offset: frame.offset,
                easing: frame.easing,
                value: frame.value.0.iter().map(function).collect::<Option<_>>()?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Track {
        timing: track.timing,
        frames,
    })
}

#[cfg(test)]
mod tests;
