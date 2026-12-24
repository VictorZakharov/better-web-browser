use super::*;
use crate::engine::motion::{Direction, Easing};

fn describe(property: &str, transition: bool, values: &[&str]) -> EffectDescription {
    let last = (values.len() - 1) as f64;
    EffectDescription {
        property: property.into(),
        transition,
        timing: Timing {
            anchor: 0,
            hold: 0.0,
            rate: 1.0,
            delay: 0.0,
            duration: 1000.0,
            iterations: 1.0,
            iteration_start: 0.0,
            direction: Direction::Normal,
            fills_backwards: false,
            easing: Easing::Linear,
        },
        frames: values
            .iter()
            .enumerate()
            .map(|(index, value)| Frame {
                offset: index as f64 / last,
                easing: Easing::Linear,
                value: (*value).into(),
            })
            .collect(),
    }
}

#[test]
fn percentages_resolve_against_the_reference_box() {
    let mut effects = CompositedEffects::default();
    let values = [
        "translateY(0%) skewY(0rad)",
        "translateY(-50%) skewY(0.5rad)",
    ];
    assert!(effects.insert(describe("transform", false, &values)));
    let mut style = ComputedStyle::initial();
    style.translate = individual::IndividualTranslate::parse("-50% 10px").unwrap();
    style.composited = Some(Arc::new(effects));
    let parts = style.transform_parts(200.0, 80.0).unwrap();
    // `translate` stays still in front of the moving `transform`.
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].rest.translation(), Some((-100.0, 10.0)));
    let track = parts[1].track.as_ref().unwrap();
    assert_eq!(
        track.frames[1].value,
        [
            Function::Translate([0.0, -40.0]),
            Function::Skew([0.0, 0.5])
        ]
    );
    assert!(style.has_transform() && !style.has_opacity_group());
}

#[test]
fn effects_that_need_the_renderer_are_refused() {
    let mut effects = CompositedEffects::default();
    for (property, values) in [
        ("transform", ["matrix(2, 0, 0, 2, 0, 0)", "none"]),
        ("transform", ["scale(2)", "rotate(1rad)"]),
        ("transform", ["var(--x)", "none"]),
        ("opacity", ["", "1"]),
        ("width", ["1px", "2px"]),
    ] {
        assert!(
            !effects.insert(describe(property, false, &values)),
            "{property}: {values:?}"
        );
    }
    assert!(effects.is_empty());
}

#[test]
fn important_declarations_stop_animations_but_not_transitions() {
    let mut effects = CompositedEffects::default();
    assert!(effects.insert(describe("opacity", false, &["0", "50%"])));
    assert!(effects.insert(describe("scale", true, &["none", "2"])));
    effects.yield_to_important("transform");
    assert!(effects.opacity().is_some());
    effects.yield_to_important("all");
    assert!(effects.opacity().is_none() && effects.has_transform());
}
