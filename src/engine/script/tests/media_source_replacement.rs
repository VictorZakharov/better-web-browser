//! Players that change the quality place, resize and replace what is buffered.
use super::media_source_live::{media_event, output, playing};
use super::media_source_segments::MediaTaskTestRuntime;
use super::*;

/// Shaka Player sets the start of the segment as the offset when it changes the quality.
/// https://www.w3.org/TR/media-source-2/#dom-appendmode-sequence
#[test]
fn sequence_mode_puts_media_where_the_offset_says() {
    let (dom, _runtime, _) = playing(
        r#"const steps = [
            () => { audio.mode = 'sequence'; audio.timestampOffset = 2; audio.appendBuffer(frame(5000)); },
            () => audio.appendBuffer(frame(5020)),
            // A jump in the stream does not leave a gap.
            () => audio.appendBuffer(frame(9000)),
            () => { audio.abort(); audio.appendBuffer(frame(100)); },
            () => { audio.abort(); audio.timestampOffset = 3; audio.appendBuffer(frame(3000)); },
            () => { audio.mode = 'other'; report(audio.mode); }
        ];
        const next = () => {
            report(ranges(audio) + '@' + audio.timestampOffset.toFixed(2));
            steps.shift()?.();
        };
        audio.addEventListener('updateend', next);
        next();"#,
        0.0,
        1.0,
    );
    assert_eq!(
        output(&dom),
        "0-1@0.00;0-1,2-2.02@-3.00;0-1,2-2.04@-3.00;0-1,2-2.06@-6.96;0-1,2-2.08@1.96;\
         0-1,2-2.08,3-3.02@0.00;sequence;"
    );
}

/// The first picture is shown some frames after it is decoded.
#[test]
fn a_decode_time_before_zero_moves_into_the_composition_offsets() {
    let (_dom, _runtime, actions) = playing(
        r#"const run = words(0x000b01, 2, 0, 40, 1, 80, 40, 1, 120);
        const fragment = join(box('moof', box('traf', join(box('tfhd', words(0x020000, 1)),
            box('tfdt', words(0, 1400)), box('trun', run)))), box('mdat', [1, 1]));
        video.mode = 'sequence';
        video.appendBuffer(fragment);"#,
        0.0,
        1.0,
    );
    let video = actions
        .iter()
        .find_map(|action| match &action.command {
            ScriptMediaCommand::AppendAdaptive { video_bytes, .. } if !video_bytes.is_empty() => {
                Some(video_bytes)
            }
            _ => None,
        })
        .expect("the append is sent");
    let after = |kind: &[u8]| {
        let start = video.windows(4).rposition(|bytes| bytes == kind).unwrap() + 4;
        video[start..]
            .chunks_exact(4)
            .map(|word| i32::from_be_bytes(word.try_into().unwrap()))
            .take(9)
            .collect::<Vec<_>>()
    };
    assert_eq!(after(b"tfdt")[1], 0);
    let run = after(b"trun");
    assert_eq!(run[0] as u32 >> 24, 1, "signed offsets");
    // The first frame lands on the 20 ms that are already buffered.
    assert_eq!((run[5], run[8]), (20, 60));
}

#[test]
fn a_new_picture_size_is_announced_once() {
    let (dom, mut runtime, _) = playing(
        "movie.addEventListener('resize', () => report(movie.videoWidth + 'x' + movie.videoHeight));",
        0.0,
        1.0,
    );
    for (width, height) in [(320, 240), (640, 480), (640, 480), (0, 0)] {
        let mut event = media_event(&dom, "time", 0.5, 1.0);
        if let UserInputEvent::Media {
            width: event_width,
            height: event_height,
            ..
        } = &mut event
        {
            (*event_width, *event_height) = (width, height);
        }
        let outcome = runtime.dispatch_media_and_tasks(event).outcome;
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    }
    assert_eq!(output(&dom), "640x480;");
}

#[test]
fn a_long_segment_fits_in_one_append() {
    let (dom, _runtime, actions) = playing(
        r#"const segment = (time, size) => {
            const header = frame(time, []), bytes = new Uint8Array(header.length + size);
            bytes.set(header);
            new DataView(bytes.buffer).setUint32(header.length - 8, size + 8);
            return bytes;
        };
        const mebibytes = 1024 * 1024;
        try { video.appendBuffer(segment(20, 25 * mebibytes)); } catch (error) { report(error.name); }
        report(video.updating);
        video.appendBuffer(segment(20, 12 * mebibytes));
        report(video.updating);"#,
        0.0,
        1.0,
    );
    assert_eq!(output(&dom), "QuotaExceededError;false;true;");
    let sent = actions.iter().any(|action| {
        matches!(&action.command, ScriptMediaCommand::AppendAdaptive { video_bytes, .. }
            if video_bytes.len() > 12 * 1024 * 1024)
    });
    assert!(sent);
}
