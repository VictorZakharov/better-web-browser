use super::*;

fn timing(duration: f64) -> Timing {
    Timing {
        anchor: 0,
        hold: 0.0,
        rate: 1.0,
        delay: 0.0,
        duration,
        iterations: 1.0,
        iteration_start: 0.0,
        direction: Direction::Normal,
        fills_backwards: false,
        easing: Easing::Linear,
    }
}

fn track<T>(timing: Timing, values: Vec<T>) -> Track<T> {
    let last = (values.len() - 1) as f64;
    Track {
        timing,
        frames: values
            .into_iter()
            .enumerate()
            .map(|(index, value)| Frame {
                offset: index as f64 / last,
                easing: Easing::Linear,
                value,
            })
            .collect(),
    }
}

fn close(left: f64, right: f64) {
    assert!((left - right).abs() < 1e-5, "{left} is not {right}");
}

#[test]
fn opacity_follows_its_keyframes_and_holds_the_last_until_the_renderer_catches_up() {
    let track = track(timing(1000.0), vec![0.0_f32, 1.0, 0.5]);
    assert!(track.is_valid(|value| value.is_finite()));
    close(track.sample(250_000).unwrap().into(), 0.5);
    close(track.sample(750_000).unwrap().into(), 0.75);
    close(track.sample(9_000_000).unwrap().into(), 0.5);
    assert!(track.timing.sample(999_000).running);
    assert!(!track.timing.sample(1_000_000).running);
}

#[test]
fn a_delayed_effect_applies_early_only_when_it_fills_backwards() {
    let mut delayed = timing(1000.0);
    delayed.delay = 500.0;
    let waiting = delayed.sample(100_000);
    assert_eq!((waiting.progress, waiting.running), (None, true));
    delayed.fills_backwards = true;
    assert_eq!(delayed.sample(100_000).progress, Some(0.0));
    close(delayed.sample(1_000_000).progress.unwrap(), 0.5);
}

#[test]
fn iterations_alternate_and_repeat_without_end() {
    let mut endless = timing(1000.0);
    endless.iterations = f64::INFINITY;
    endless.direction = Direction::Alternate;
    // A negative delay starts inside the first iteration.
    endless.delay = -250.0;
    close(endless.sample(0).progress.unwrap(), 0.25);
    close(endless.sample(1_000_000).progress.unwrap(), 0.75);
    close(endless.sample(2_000_000).progress.unwrap(), 0.25);
    assert!(endless.sample(i64::MAX).running);
    endless.direction = Direction::AlternateReverse;
    close(endless.sample(0).progress.unwrap(), 0.75);
}

#[test]
fn a_finite_effect_ends_on_the_final_keyframe_of_its_last_iteration() {
    let mut twice = timing(1000.0);
    twice.iterations = 2.0;
    assert_eq!(twice.sample(5_000_000).progress, Some(1.0));
    twice.direction = Direction::Alternate;
    assert_eq!(twice.sample(5_000_000).progress, Some(0.0));
    twice.iterations = 1.5;
    twice.direction = Direction::Normal;
    assert_eq!(twice.sample(5_000_000).progress, Some(0.5));
}

#[test]
fn a_rate_scales_local_time_from_the_anchor() {
    let mut reversed = timing(1000.0);
    reversed.anchor = 2_000_000;
    reversed.hold = 1000.0;
    reversed.rate = -2.0;
    close(reversed.sample(2_250_000).progress.unwrap(), 0.5);
    let ended = reversed.sample(4_000_000);
    assert_eq!((ended.progress, ended.running), (Some(0.0), false));
}

#[test]
fn easing_text_matches_the_css_functions() {
    let ease = Easing::parse("ease-in-out").unwrap();
    close(ease.at(0.5), 0.5);
    assert!(ease.at(0.2) < 0.2);
    assert_eq!(
        Easing::parse("cubic-bezier(0.42, 0, 0.58, 1)"),
        Some(ease),
        "a named curve is its cubic-bezier"
    );
    for (text, values) in [
        ("steps(4, end)", [0.0, 0.25, 0.75]),
        ("steps(4, start)", [0.25, 0.5, 1.0]),
        ("steps(4, jump-both)", [0.2, 0.4, 0.8]),
        ("steps(4, jump-none)", [0.0, 1.0 / 3.0, 1.0]),
    ] {
        let steps = Easing::parse(text).unwrap();
        for (progress, value) in [0.0, 0.3, 0.8].into_iter().zip(values) {
            close(steps.at(progress), value);
        }
    }
    for text in ["steps(1, jump-none)", "steps(0)", "linear(0, 1)", "bounce"] {
        assert_eq!(Easing::parse(text), None, "{text}");
    }
}

#[test]
fn transform_parts_compose_in_property_order_around_the_origin() {
    let turn = track(
        timing(1000.0),
        vec![vec![], vec![Function::Rotate(std::f64::consts::PI)]],
    );
    let mut motion = TransformMotion {
        origin: [10.0, 10.0],
        parts: Arc::from([
            TransformPart {
                rest: Affine2D::translate(100.0, 0.0),
                track: None,
            },
            TransformPart {
                rest: Affine2D::IDENTITY,
                track: Some(turn),
            },
        ]),
    };
    assert!(motion.is_valid());
    // Halfway, a quarter turn about (10, 10), then 100 px to the right.
    let (x, y) = motion.sample(500_000).point(20.0, 10.0);
    close(x, 110.0);
    close(y, 20.0);
    motion.translate(5.0, 0.0);
    let (x, y) = motion.sample(500_000).point(25.0, 10.0);
    close(x, 115.0);
    close(y, 20.0);
    assert!(motion.is_running(500_000) && !motion.is_running(2_000_000));
}

#[test]
fn keyframes_with_different_functions_are_not_admitted() {
    let mixed = track(
        timing(1000.0),
        vec![vec![Function::Scale([2.0; 2])], vec![Function::Rotate(1.0)]],
    );
    assert!(!mixed.is_interpolable());
}

#[test]
fn the_shared_clock_does_not_run_backwards() {
    let first = clock::micros();
    std::thread::sleep(std::time::Duration::from_millis(2));
    let elapsed = clock::micros() - first;
    assert!((2_000..2_000_000).contains(&elapsed), "{elapsed}");
}
