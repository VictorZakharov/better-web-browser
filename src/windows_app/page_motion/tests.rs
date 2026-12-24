use super::*;
use better_web_browser::engine::affine::Affine2D;
use better_web_browser::engine::css::Color;
use better_web_browser::engine::motion::{
    Direction, Easing, Frame, Function, Timing, Track, TransformMotion, TransformPart,
};
use std::sync::Arc;

fn rect(x: f32, y: f32, width: f32, height: f32) -> RectF {
    RectF {
        x,
        y,
        width,
        height,
    }
}

fn track<T>(from: T, to: T) -> Track<T> {
    Track {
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
        frames: [(0.0, from), (1.0, to)]
            .into_iter()
            .map(|(offset, value)| Frame {
                offset,
                easing: Easing::Linear,
                value,
            })
            .collect(),
    }
}

fn ink(rect: RectF) -> DisplayItem {
    DisplayItem::SolidRect {
        rect,
        color: Color::BLACK,
        radius: 0.0,
    }
}

/// An opacity group with still ink and a box that slides 200 pixels to the right.
fn page() -> Vec<DisplayItem> {
    let bounds = rect(0.0, 0.0, 10.0, 10.0);
    vec![
        DisplayItem::BeginOpacity {
            bounds,
            opacity: 1.0,
            track: Some(Arc::new(track(1.0, 0.0))),
        },
        ink(rect(0.0, 20.0, 10.0, 10.0)),
        DisplayItem::BeginTransform {
            bounds,
            matrix: Affine2D::IDENTITY,
            motion: Some(Box::new(TransformMotion {
                origin: [5.0, 5.0],
                parts: Arc::from([TransformPart {
                    rest: Affine2D::IDENTITY,
                    track: Some(track(vec![], vec![Function::Translate([200.0, 0.0])])),
                }]),
            })),
        },
        ink(bounds),
        DisplayItem::EndTransform { bounds },
        DisplayItem::EndOpacity { bounds },
    ]
}

#[test]
fn a_sample_moves_the_group_and_every_bound_around_it() {
    let mut items = page();
    let mut motion = PageMotion::default();
    motion.rebuild(&items);
    motion.apply(&mut items, 500_000);
    let DisplayItem::BeginTransform { bounds, matrix, .. } = &items[2] else {
        panic!();
    };
    assert_eq!(matrix.translation(), Some((100.0, 0.0)));
    assert_eq!(*bounds, rect(100.0, 0.0, 10.0, 10.0));
    let DisplayItem::BeginOpacity {
        bounds, opacity, ..
    } = &items[0]
    else {
        panic!();
    };
    assert_eq!(*bounds, rect(0.0, 0.0, 110.0, 30.0));
    assert!((opacity - 0.5).abs() < 1e-6);
    // Sampling is repeatable: bounds never grow from one frame to the next.
    motion.apply(&mut items, 0);
    let mut again = page();
    motion.apply(&mut again, 0);
    assert_eq!(items, again);
}

#[test]
fn only_effects_that_last_are_worth_a_device() {
    let items = page();
    let mut motion = PageMotion::default();
    motion.rebuild(&items);
    assert!(motion.is_worth_composing(&items, 0));
    assert!(!motion.is_worth_composing(&items, 600_000));
    assert!(motion.is_running(&items, 600_000));
    assert!(!motion.is_running(&items, 1_000_000));
}

#[test]
fn a_page_without_effects_keeps_no_groups() {
    let mut motion = PageMotion::default();
    motion.rebuild(&page()[1..2]);
    assert!(!motion.is_running(&page()[1..2], 0));
    assert!(motion.groups.is_empty());
}
