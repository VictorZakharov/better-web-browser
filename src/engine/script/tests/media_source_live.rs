//! Live players append single audio frames for hours.
use super::media_source_segments::{MediaTaskTestRuntime, execute_media_source};
use super::*;

/// Opens a source that holds `buffered` seconds and plays at `current_time`, then runs `script`.
fn playing(
    script: &str,
    current_time: f64,
    buffered: f64,
) -> (
    super::super::super::dom::Dom,
    ScriptRuntime,
    Vec<ScriptMediaCommand>,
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
            box('trak', box('mdia', box('mdhd', words(0, 0, 0, 1000, 0, 0)))),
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
    let commands = loaded
        .outcome
        .media_actions
        .into_iter()
        .map(|action| action.command)
        .collect();
    (dom, runtime, commands)
}

fn media_event(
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

fn output(dom: &super::super::super::dom::Dom) -> String {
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
    let (dom, _runtime, commands) = playing(
        r#"audio.addEventListener('updateend', () => report(ranges(audio) + ' ' + ranges(video)));
        audio.appendBuffer(frame(200000));"#,
        150.0,
        200.0,
    );
    assert_eq!(output(&dom), "120-200.02 120-200;");
    let retained = commands.iter().find_map(|command| match command {
        ScriptMediaCommand::AppendAdaptive {
            retain_from_100ns, ..
        } => Some(*retain_from_100ns),
        _ => None,
    });
    assert_eq!(retained, Some(1_200_000_000));
}
