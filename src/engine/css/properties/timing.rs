//! Animation and transition settings, which share one parser per family.

use super::values::{animations, transitions};
use super::*;

pub(super) const PROPERTIES: &[Property] = &[
    Property::new(&["animation"])
        .apply(apply_animation)
        .copy(|style, source, _| style.animation = Arc::clone(&source.animation))
        .accepts(is_animation),
    Property::new(&animations::PROPERTIES)
        .apply(apply_animation)
        .copy(|style, source, name| {
            Arc::make_mut(&mut style.animation).copy_property(&source.animation, name);
        })
        .css_text(|style, name| style.animation.property_value(name).unwrap_or_default())
        .css_text_for_aliases()
        .accepts(is_animation),
    Property::new(&["transition"])
        .apply(apply_transition)
        .copy(|style, source, _| style.transition = Arc::clone(&source.transition))
        .accepts(is_transition),
    Property::new(&["transition-property"])
        .apply(apply_transition)
        .copy(copy_transition)
        .css_text(|style, _| style.transition.properties.join(", "))
        .accepts(is_transition),
    Property::new(&["transition-duration"])
        .apply(apply_transition)
        .copy(copy_transition)
        .css_text(|style, _| transitions::serialize_times(&style.transition.durations))
        .accepts(is_transition),
    Property::new(&["transition-delay"])
        .apply(apply_transition)
        .copy(copy_transition)
        .css_text(|style, _| transitions::serialize_times(&style.transition.delays))
        .accepts(is_transition),
    Property::new(&["transition-timing-function"])
        .apply(apply_transition)
        .copy(copy_transition)
        .css_text(|style, _| style.transition.easings.join(", "))
        .accepts(is_transition),
];

fn apply_animation(style: &mut ComputedStyle, declared: &Declared<'_>) {
    let settings = Arc::make_mut(&mut style.animation);
    animations::apply(settings, declared.name, declared.value);
}

fn apply_transition(style: &mut ComputedStyle, declared: &Declared<'_>) {
    let settings = Arc::make_mut(&mut style.transition);
    transitions::apply(settings, declared.name, declared.value);
}

fn copy_transition(style: &mut ComputedStyle, source: &ComputedStyle, name: &str) {
    Arc::make_mut(&mut style.transition).copy_property(&source.transition, name);
}

fn is_animation(candidate: &Candidate<'_>) -> bool {
    let mut settings = animations::AnimationSettings::default();
    animations::apply(&mut settings, candidate.name, candidate.authored)
}

fn is_transition(candidate: &Candidate<'_>) -> bool {
    transitions::supports(candidate.name, candidate.value)
}
