//! Running transform and opacity effects reach the browser process with their keyframes, so that
//! it can keep them moving while the page is busy.
use super::support::*;
use better_web_browser::engine::DisplayItem;
use better_web_browser::engine::motion::{Direction, Function, OpacityTrack, TransformMotion};
use better_web_browser::renderer_process::{RendererEvent, RendererSession};
use better_web_browser::renderer_protocol::RendererPresentation;
use std::sync::Arc;
use std::time::{Duration, Instant};

const FRAME: Duration = Duration::from_millis(17);

fn motions(presentation: &RendererPresentation) -> Vec<TransformMotion> {
    presentation
        .layout
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::BeginTransform { motion, .. } => motion.as_deref().cloned(),
            _ => None,
        })
        .collect()
}

fn tracks(presentation: &RendererPresentation) -> Vec<Arc<OpacityTrack>> {
    presentation
        .layout
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::BeginOpacity { track, .. } => track.clone(),
            _ => None,
        })
        .collect()
}

/// Advances the page's timers `step` at a time until it shows what `wanted` describes. Effects run
/// on the real clock.
fn advance_until(
    session: &RendererSession,
    initial: &RendererPresentation,
    step: Duration,
    wanted: &str,
    matches: impl Fn(&RendererPresentation) -> bool,
) -> RendererPresentation {
    if matches(initial) {
        return initial.clone();
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        session.advance_time(initial.document, step, 64).unwrap();
        loop {
            match session.wait_for_event(Duration::from_secs(3)).unwrap() {
                RendererEvent::Presentation(shown) => {
                    acknowledge(session, &shown);
                    if matches(&shown) {
                        return *shown;
                    }
                    if shown.clock_advanced {
                        break;
                    }
                }
                RendererEvent::RuntimeUpdate(update) => {
                    assert!(
                        update.runtime.errors.is_empty(),
                        "{:?}",
                        update.runtime.errors
                    );
                    if update.clock_advanced {
                        break;
                    }
                }
                RendererEvent::Diagnostic { .. } => {}
                event => panic!("unexpected event while waiting for {wanted}: {event:?}"),
            }
        }
    }
    panic!("no presentation: {wanted}");
}

fn page(style: &str, body: &str, script: &str) -> String {
    format!(
        "<!doctype html><style>body{{margin:0}}i{{display:block;width:40px;height:20px;background:red}}
        {style}</style>{body}<script>{script}</script>"
    )
}

#[test]
fn css_animations_carry_their_keyframes_until_they_are_cancelled() {
    let _serial = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let mut session = RendererSession::launch(options()).expect("launch hidden renderer");
    let html = page(
        "@keyframes sway{from{transform:translateX(10px) rotate(0deg);opacity:.2}
            to{transform:translateX(50px) rotate(90deg);opacity:.8}}
        #a{animation:sway 40s linear infinite alternate}#a.off{animation:none}",
        "<i id=a></i>",
        "setTimeout(() => a.className = 'off', 20000)",
    );
    let initial = load_html_document(&session, 7101, &html);
    acknowledge(&session, &initial);
    let shown = advance_until(
        &session,
        &initial,
        FRAME,
        "a described animation",
        |shown| !motions(shown).is_empty(),
    );
    let motion = motions(&shown).remove(0);
    let track = motion
        .parts
        .iter()
        .find_map(|part| part.track.as_ref())
        .expect("a transform track");
    assert_eq!(track.timing.duration, 40_000.0);
    assert_eq!(track.timing.direction, Direction::Alternate);
    assert!(track.timing.iterations.is_infinite());
    assert_eq!(track.frames.len(), 2);
    assert!(
        matches!(
            track.frames[1].value[..],
            [Function::Translate(_), Function::Rotate(_)]
        ),
        "{:?}",
        track.frames[1].value
    );
    let opacity = tracks(&shown);
    assert_eq!(opacity.len(), 1);
    assert_eq!(
        (opacity[0].frames[0].value, opacity[0].frames[1].value),
        (0.2, 0.8)
    );

    advance_until(
        &session,
        &shown,
        Duration::from_secs(20),
        "no effect after cancelling",
        |shown| motions(shown).is_empty() && tracks(shown).is_empty(),
    );
    session.shutdown().unwrap();
}

#[test]
fn effects_that_the_browser_process_cannot_sample_stay_with_the_page() {
    let _serial = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let mut session = RendererSession::launch(options()).expect("launch hidden renderer");
    // One element per reason, and `#ok` to show that the page did describe its effects.
    let html = page(
        "#important{opacity:.5!important}",
        "<i id=important></i><i id=paused></i><i id=covered></i><i id=percent></i><i id=ok></i>",
        "const run = (element, frames, options) => element.animate(frames, {duration: 40000, ...options});
        run(important, {opacity: [0, 1]});
        run(paused, {transform: ['scale(1)', 'scale(2)']}).pause();
        run(covered, {opacity: [0, 1]});
        run(covered, {opacity: [1, 0]}, {delay: 30000});
        run(percent, {width: ['10%', '20%']});
        run(ok, {transform: ['translateY(-50%) skewY(.1rad)', 'translateY(50%) skewY(.2rad)']},
            {iterations: Infinity});",
    );
    let initial = load_html_document(&session, 7102, &html);
    acknowledge(&session, &initial);
    let shown = advance_until(&session, &initial, FRAME, "the described effect", |shown| {
        !motions(shown).is_empty()
    });
    let motions = motions(&shown);
    assert_eq!(motions.len(), 1, "{motions:?}");
    // Percentages resolve against the element's own 20 px height.
    let track = motions[0]
        .parts
        .iter()
        .find_map(|part| part.track.as_ref())
        .unwrap();
    assert!(
        matches!(track.frames[0].value[0], Function::Translate([_, y]) if y == -10.0),
        "{:?}",
        track.frames[0].value
    );
    assert!(tracks(&shown).is_empty(), "{:?}", tracks(&shown));
    session.shutdown().unwrap();
}

#[test]
fn a_transition_is_described_for_as_long_as_it_runs() {
    let _serial = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let mut session = RendererSession::launch(options()).expect("launch hidden renderer");
    let html = page(
        "#bar{transform:scaleX(.1);transition:transform 2s ease-out}",
        "<i id=bar></i>",
        "setTimeout(() => bar.style.transform = 'scaleX(.6)', 10000);
",
    );
    let initial = load_html_document(&session, 7103, &html);
    acknowledge(&session, &initial);
    assert!(motions(&initial).is_empty());
    let shown = advance_until(
        &session,
        &initial,
        Duration::from_secs(10),
        "a described transition",
        |shown| !motions(shown).is_empty(),
    );
    let motion = motions(&shown).remove(0);
    let track = motion
        .parts
        .iter()
        .find_map(|part| part.track.as_ref())
        .unwrap();
    assert_eq!(track.timing.duration, 2_000.0);
    assert!(matches!(track.frames[0].value[0], Function::Scale([x, _]) if (x - 0.1).abs() < 1e-6));
    assert!(matches!(track.frames[1].value[0], Function::Scale([x, _]) if (x - 0.6).abs() < 1e-6));
    advance_until(
        &session,
        &shown,
        FRAME,
        "no effect after the end",
        |shown| motions(shown).is_empty(),
    );
    session.shutdown().unwrap();
}
