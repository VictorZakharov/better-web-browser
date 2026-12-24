//! Registers running effects with the document, so that the browser process can sample them
//! while the page is busy.
use super::*;
use crate::engine::css::transform::motion::{CompositedEffects, EffectDescription};
use crate::engine::motion::{Direction, Easing, Frame, MAX_FRAMES, Timing};
use crate::engine::script::binding_helpers::argument_id;

/// `setCompositedEffects(node, effects)` replaces the target's effects. Returns one boolean per
/// effect: whether the browser process can sample it.
pub(in crate::engine::script) fn set_composited_effects(
    args: &[JsValue],
    state: &mut HostState,
) -> JsValue {
    let Some(node) = state.node(argument_id(args, 1)) else {
        return JsValue::Array(Vec::new());
    };
    // SVG content and foreign trees are painted as images, which have no paint groups to move.
    let admits = node.namespace_uri() == Some("http://www.w3.org/1999/xhtml");
    let mut effects = CompositedEffects::default();
    let accepted = array(args.get(2))
        .iter()
        .map(|value| {
            let accepted = admits
                && describe(array(Some(value)), &state.performance_clock)
                    .is_some_and(|effect| effects.insert(effect));
            JsValue::Boolean(accepted)
        })
        .collect();
    let before = state.document.document_mutation_version();
    if node.set_composited_effects(effects) {
        state.effect_style_changed(&node, before);
        let revision = state.css_animation_revision;
        state.record_mutation(Some(&node), MutationKind::StyleOverlay);
        // Running effects do not change the authored animation list.
        state.css_animation_revision = revision;
    }
    JsValue::Array(accepted)
}

fn array(value: Option<&JsValue>) -> &[JsValue] {
    match value {
        Some(JsValue::Array(values)) => values,
        _ => &[],
    }
}

/// `[property, transition, anchor, hold, rate, delay, duration, iterations, iterationStart,
/// direction, fillsBackwards, easing, [offset, value, easing, ...]]`
fn describe(
    values: &[JsValue],
    clock: &performance_clock::PerformanceClock,
) -> Option<EffectDescription> {
    let number = |index: usize| values.get(index)?.as_number();
    let text = |index: usize| text(values.get(index)?);
    let boolean = |index: usize| matches!(values.get(index), Some(JsValue::Boolean(true)));
    let timing = Timing {
        anchor: clock.shared_micros(number(2)?)?,
        hold: number(3)?,
        rate: number(4)?,
        delay: number(5)?,
        duration: number(6)?,
        iterations: number(7)?,
        iteration_start: number(8)?,
        direction: match text(9)?.as_str() {
            "normal" => Direction::Normal,
            "reverse" => Direction::Reverse,
            "alternate" => Direction::Alternate,
            "alternate-reverse" => Direction::AlternateReverse,
            _ => return None,
        },
        fills_backwards: boolean(10),
        easing: easing(&text(11)?)?,
    };
    let frames = array(values.get(12));
    if !frames.len().is_multiple_of(3) || frames.len() > MAX_FRAMES * 3 {
        return None;
    }
    let frames = frames
        .chunks_exact(3)
        .map(|frame| {
            Some(Frame {
                offset: frame[0].as_number()?,
                value: self::text(&frame[1])?,
                easing: easing(&self::text(&frame[2])?)?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(EffectDescription {
        property: text(0)?,
        transition: boolean(1),
        timing,
        frames,
    })
}

fn easing(value: &str) -> Option<Easing> {
    Easing::parse(&crate::engine::css::normalize_easing(value)?)
}

fn text(value: &JsValue) -> Option<String> {
    match value {
        JsValue::String(value) => Some(value.clone()),
        JsValue::Utf16(value) => String::from_utf16(value.units()).ok(),
        _ => None,
    }
}
