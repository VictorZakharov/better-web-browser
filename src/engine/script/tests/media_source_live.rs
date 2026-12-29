//! Live players append single audio frames for hours.
use super::media_source_segments::{MediaTaskTestRuntime, execute_media_source};
use super::*;

/// Opens a source that holds `buffered` seconds and plays at `current_time`, then runs `script`.
pub(super) fn playing(
    script: &str,
    current_time: f64,
    buffered: f64,
) -> (
    super::super::super::dom::Dom,
    ScriptRuntime,
    Vec<ScriptMediaAction>,
) {
    let (dom, mut runtime, outcome) = execute_media_source(&format!(
        r#"<video id="movie"></video><output></output><script>
        const box = (kind, payload) => {{
            const bytes = new Uint8Array(payload.length + 8);
            new DataView(bytes.buffer).setUint32(0, bytes.length);
            bytes.set([...kind].map(character => character.charCodeAt(0)), 4);
            bytes.set(payload, 8);
            return bytes;
        }};
        const join = (...parts) => new Uint8Array(parts.flatMap(part => [...part]));
        const words = (...values) => values.flatMap(value =>
            [value >>> 24, value >>> 16 & 255, value >>> 8 & 255, value & 255]);
        // A timescale of 1000, so that every number below is in milliseconds.
        const initialization = join(box('ftyp', []), box('moov', join(
            box('trak', join(box('tkhd', words(0, 0, 0, 1)), box('mdia', box('mdhd', words(0, 0, 0, 1000, 0, 0))))),
            box('mvex', box('trex', words(0, 1, 1, 20, 0, 0))))));
        const frame = (time, payload = [1]) => join(box('moof', box('traf', join(
            box('tfhd', words(0x020000, 1)), box('tfdt', words(0, time)),
            box('trun', words(0x000001, 1, 0))))), box('mdat', payload));
        const report = value => document.querySelector('output').textContent += value + ';';
        const ranges = buffer => Array.from({{ length: buffer.buffered.length }},
            (_, index) => buffer.buffered.start(index) + '-' + buffer.buffered.end(index)).join();
        const source = new MediaSource();
        let video, audio;
        source.addEventListener('sourceopen', () => {{
            video = source.addSourceBuffer('video/mp4; codecs="avc1.4d401e"');
            audio = source.addSourceBuffer('audio/mp4; codecs="mp4a.40.2"');
            video.appendBuffer(join(initialization, frame(0)));
            audio.appendBuffer(join(initialization, frame(0)));
            audio.addEventListener('updateend', () => {{ {script} }}, {{ once: true }});
        }});
        movie.src = URL.createObjectURL(source);
        </script>"#
    ));
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    let loaded =
        runtime.dispatch_media_and_tasks(media_event(&dom, "loaded", current_time, buffered));
    assert!(
        loaded.outcome.errors.is_empty(),
        "{:?}",
        loaded.outcome.errors
    );
    (dom, runtime, loaded.outcome.media_actions)
}

pub(super) fn media_event(
    dom: &super::super::super::dom::Dom,
    disposition: &'static str,
    current_time: f64,
    end: f64,
) -> UserInputEvent {
    UserInputEvent::Media {
        target: dom.elements_named("video").next().unwrap(),
        request_id: 0,
        disposition,
        current_time,
        duration: end,
        width: 320,
        height: 240,
        buffered: Some([[0.0, end]; 2]),
    }
}

pub(super) fn output(dom: &super::super::super::dom::Dom) -> String {
    dom.elements_named("output").next().unwrap().text_content()
}

#[test]
fn single_audio_frames_are_confirmed_before_the_decoder_answers() {
    let (dom, _runtime, _) = playing(
        r#"let time = 1000;
        audio.addEventListener('updateend', () => {
            report(ranges(audio));
            if ((time += 20) < 1060) audio.appendBuffer(frame(time));
        });
        audio.appendBuffer(frame(time));"#,
        0.0,
        1.0,
    );
    assert_eq!(output(&dom), "0-1.02;0-1.04;0-1.06;");
}

#[test]
fn an_append_without_readable_times_waits_for_the_decoder() {
    let (dom, mut runtime, _) = playing(
        r#"audio.addEventListener('updateend', () => report(ranges(audio)));
        audio.appendBuffer(join(box('moof', []), box('mdat', [1])));"#,
        0.0,
        1.0,
    );
    assert_eq!(output(&dom), "");
    let appended = runtime.dispatch_media_and_tasks(media_event(&dom, "appended", 0.0, 2.0));
    assert!(appended.outcome.errors.is_empty());
    assert_eq!(output(&dom), "0-2;");
}

#[test]
fn played_media_is_dropped_and_the_decoder_is_told() {
    let (dom, _runtime, actions) = playing(
        r#"audio.addEventListener('updateend', () => report(ranges(audio) + ' ' + ranges(video)));
        audio.appendBuffer(frame(200000));"#,
        150.0,
        200.0,
    );
    assert_eq!(output(&dom), "120-200.02 120-200;");
    let retained = actions.iter().find_map(|action| match &action.command {
        ScriptMediaCommand::AppendAdaptive {
            retain_from_100ns, ..
        } => Some(*retain_from_100ns),
        _ => None,
    });
    assert_eq!(retained, Some(1_200_000_000));
}

#[test]
fn the_timestamp_offset_moves_appended_media() {
    let (dom, _runtime, actions) = playing(
        r#"for (const value of [NaN, Infinity]) {
            try { audio.timestampOffset = value; report('accepted'); } catch (error) { report(error.name); }
        }
        audio.timestampOffset = -5000;
        report(audio.timestampOffset);
        audio.addEventListener('updateend', () => report(ranges(audio)));
        audio.appendBuffer(frame(5001000));
        try { audio.timestampOffset = 1; } catch (error) { report(error.name); }"#,
        0.0,
        1.0,
    );
    assert_eq!(
        output(&dom),
        "TypeError;TypeError;-5000;InvalidStateError;0-1.02;"
    );
    let audio = actions.iter().find_map(|action| match &action.command {
        ScriptMediaCommand::AppendAdaptive { audio_bytes, .. } => Some(audio_bytes),
        _ => None,
    });
    let audio = audio.expect("the append is sent");
    let time = audio.windows(4).rposition(|kind| kind == b"tfdt").unwrap() + 8;
    assert_eq!(audio[time..time + 4], 1000_u32.to_be_bytes());
}

#[test]
fn play_and_pause_take_effect_before_the_decoder_answers() {
    let (dom, mut runtime, actions) = playing(
        r#"for (const name of ['play', 'pause', 'playing']) movie.addEventListener(name, () => report(name));
        movie.play().then(() => report('resolved'), error => report(error.name));
        report(movie.paused);
        movie.pause();
        report(movie.paused);
        movie.play().then(() => report('resolved'));
        report(movie.paused);"#,
        0.0,
        1.0,
    );
    let before = output(&dom);
    assert!(before.starts_with("false;true;false;"), "{before}");
    assert!(before.contains("AbortError;"), "{before}");
    let requests: Vec<_> = actions
        .iter()
        .filter_map(|action| match action.command {
            ScriptMediaCommand::SetPlayback { playing, .. } => Some((action.request_id, playing)),
            _ => None,
        })
        .collect();
    assert_eq!(
        requests
            .iter()
            .map(|(_, playing)| *playing)
            .collect::<Vec<_>>(),
        [true, false, true]
    );
    // The late answers to the first two calls must not undo the third.
    for (request_id, playing) in requests {
        let disposition = if playing { "playing" } else { "paused" };
        let mut event = media_event(&dom, disposition, 0.0, 1.0);
        if let UserInputEvent::Media { request_id: id, .. } = &mut event {
            *id = request_id;
        }
        let answered = runtime.dispatch_media_and_tasks(event);
        assert!(answered.outcome.errors.is_empty());
    }
    let after = output(&dom);
    assert!(after.ends_with("play;playing;resolved;"), "{after}");
    assert_eq!(after.matches("pause;").count(), 1, "{after}");
}

#[test]
fn one_turn_carries_an_append_from_start_to_end() {
    let (dom, mut runtime, _) = playing(
        r#"for (const name of ['updatestart', 'update', 'updateend'])
            audio.addEventListener(name, () => report(name));
        setTimeout(() => { audio.appendBuffer(frame(1000)); }, 5);"#,
        0.0,
        1.0,
    );
    // The embedder grants one callback per turn: first the timer that appends, then the append.
    let ran = runtime.advance_time(Duration::from_millis(5), 1);
    assert!(ran.errors.is_empty(), "{:?}", ran.errors);
    for _ in 0..2 {
        if output(&dom).contains("updateend") {
            break;
        }
        runtime.advance_time(Duration::ZERO, 1);
    }
    assert_eq!(output(&dom), "updatestart;update;updateend;");
}

#[test]
fn repeated_headers_are_dropped_and_changed_or_overlapping_data_waits() {
    let (dom, mut runtime, actions) = playing(
        r#"const changed = initialization.slice();
        changed[changed.length - 1] = 9;
        const parts = [join(initialization, frame(1000)), join(initialization, frame(1020)),
            join(changed, frame(1040)), frame(1050)];
        const next = () => {
            report(ranges(audio));
            if (parts.length) audio.appendBuffer(parts.shift());
        };
        audio.addEventListener('updateend', next);
        next();"#,
        0.0,
        1.0,
    );
    let sent = |actions: &[ScriptMediaAction]| -> Vec<usize> {
        actions
            .iter()
            .filter_map(|action| match &action.command {
                ScriptMediaCommand::AppendAdaptive { audio_bytes, .. } => Some(audio_bytes),
                _ => None,
            })
            .map(|bytes| bytes.windows(4).filter(|kind| kind == b"moov").count())
            .collect()
    };
    let mut batches = sent(&actions);
    for _ in 0..6 {
        let answered = runtime.dispatch_media_and_tasks(media_event(&dom, "appended", 0.0, 1.06));
        assert!(
            answered.outcome.errors.is_empty(),
            "{:?}",
            answered.outcome.errors
        );
        batches.extend(sent(&answered.outcome.media_actions));
    }
    // Two frames that share a header, a changed header, and a frame that overlaps the last one.
    assert_eq!(batches.len(), 4, "{batches:?}");
    assert!(batches.iter().all(|count| *count == 1), "{batches:?}");
    assert!(output(&dom).contains("0-1.04;"), "{}", output(&dom));
}

#[test]
fn setting_the_same_rate_again_is_not_a_change() {
    let (dom, _runtime, _) = playing(
        r#"let events = 0;
        movie.addEventListener('ratechange', () => {
            if (++events < 20) movie.playbackRate = movie.playbackRate;
            report(events + ':' + movie.playbackRate);
        });
        movie.playbackRate = 1;
        movie.defaultPlaybackRate = 1;
        movie.playbackRate = 1.5;"#,
        0.0,
        1.0,
    );
    assert_eq!(output(&dom), "1:1.5;");
}

#[test]
fn a_pause_the_decoder_refuses_is_not_an_error() {
    let (dom, mut runtime, actions) = playing(
        "movie.pause(); movie.addEventListener('error', () => report('error'));",
        0.0,
        1.0,
    );
    let request_id = actions
        .iter()
        .find(|action| {
            matches!(
                action.command,
                ScriptMediaCommand::SetPlayback { playing: false, .. }
            )
        })
        .expect("pause is sent")
        .request_id;
    let mut event = media_event(&dom, "denied", 0.0, 1.0);
    if let UserInputEvent::Media { request_id: id, .. } = &mut event {
        *id = request_id;
    }
    let answered = runtime.dispatch_media_and_tasks(event);
    assert!(
        answered.outcome.errors.is_empty(),
        "{:?}",
        answered.outcome.errors
    );
    assert_eq!(output(&dom), "");
}
