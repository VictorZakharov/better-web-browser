//! A live stream can carry video and audio in one SourceBuffer.
use super::media_source_live::{media_event, output};
use super::media_source_segments::{MediaTaskTestRuntime, execute_media_source};
use super::*;

/// Opens a source with one buffer for both tracks. `start` appends to `buffer` when it opens.
fn open(start: &str) -> (dom::Dom, ScriptRuntime, ScriptOutcome) {
    execute_media_source(&format!(
        r#"<video id="movie"></video><output></output><script>
        const box = (kind, ...parts) => {{
            const payload = parts.flatMap(part => [...part]);
            const bytes = new Uint8Array(payload.length + 8);
            new DataView(bytes.buffer).setUint32(0, bytes.length);
            bytes.set([...kind].map(character => character.charCodeAt(0)), 4);
            bytes.set(payload, 8);
            return bytes;
        }};
        const join = (...parts) => new Uint8Array(parts.flatMap(part => [...part]));
        const text = value => [...value].map(character => character.charCodeAt(0));
        const words = (...values) => values.flatMap(value =>
            [value >>> 24, value >>> 16 & 255, value >>> 8 & 255, value & 255]);
        const track = (id, handler) => box('trak', box('tkhd', words(0, 0, 0, id)),
            box('mdia', box('mdhd', words(0, 0, 0, 1000, 0, 0)), box('hdlr', words(0, 0), text(handler))));
        const defaults = id => box('trex', words(0, id, 1, 20, 3, 0));
        const initialization = join(box('ftyp', []), box('moov', box('mvhd', []),
            track(1, 'vide'), track(2, 'soun'), box('mvex', defaults(1), defaults(2))));
        const fragment = (id, time, offset) => box('traf', box('tfhd', words(0x020000, id)),
            box('tfdt', words(0, time)), box('trun', words(1, 1, offset)));
        // One fragment with a video and an audio sample of three bytes each.
        const both = (time, video, audio) => {{
            const size = fragment(1, 0, 0).length * 2 + 8;
            return join(box('moof', fragment(1, time, size + 8), fragment(2, time, size + 11)),
                box('mdat', video, audio));
        }};
        const one = (id, time, sample) => join(
            box('moof', fragment(id, time, fragment(id, 0, 0).length + 16)), box('mdat', sample));
        const report = value => document.querySelector('output').textContent += value + ';';
        const source = new MediaSource();
        let buffer;
        source.addEventListener('sourceopen', () => {{
            buffer = source.addSourceBuffer('video/mp4;codecs="avc1.4D401E,mp4a.40.2"');
            {start}
        }}, {{ once: true }});
        movie.src = URL.createObjectURL(source);
        </script>"#
    ))
}

fn has(bytes: &[u8], part: &[u8]) -> bool {
    bytes.windows(part.len()).any(|window| window == part)
}

/// The data of the last sample, found through the offset that its track run gives.
fn last_sample(bytes: &[u8]) -> &[u8] {
    let find = |kind: &[u8]| bytes.windows(4).rposition(|window| window == kind).unwrap();
    let (fragment, run) = (find(b"moof") - 4, find(b"trun") + 4);
    let offset = i32::from_be_bytes(bytes[run + 8..run + 12].try_into().unwrap());
    let start = fragment + offset as usize;
    &bytes[start..start + 3]
}

#[test]
fn a_buffer_with_both_tracks_keeps_growing_after_playback_started() {
    let (dom, mut runtime, outcome) = open(
        "buffer.addEventListener('updateend', () => { report('done');
            if (movie.buffered.length) report(movie.buffered.end(0)); });
         // Players append what has arrived, which can end inside a box.
         buffer.appendBuffer(join(initialization, both(0, [1, 1, 1], [2, 2, 2]),
            both(20, [3, 3, 3], [4, 4, 4]).subarray(0, 50)));
         movie.addEventListener('loadedmetadata', () => setTimeout(() =>
            buffer.appendBuffer(both(20, [3, 3, 3], [4, 4, 4]).subarray(50))));",
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    let commit = outcome
        .media_actions
        .iter()
        .find_map(|action| match &action.command {
            ScriptMediaCommand::CommitAdaptive {
                video_mime_type,
                video_bytes,
                audio_mime_type,
                audio_bytes,
            } => Some((video_mime_type, video_bytes, audio_mime_type, audio_bytes)),
            _ => None,
        })
        .expect("the tracks were not split");
    assert_eq!(commit.0, "video/mp4; codecs=\"avc1.4D401E\"");
    assert_eq!(commit.2, "audio/mp4; codecs=\"mp4a.40.2\"");
    assert_eq!(last_sample(commit.1), [1, 1, 1]);
    assert_eq!(last_sample(commit.3), [2, 2, 2]);
    assert!(has(commit.1, b"vide") && !has(commit.1, b"soun"));
    assert!(has(commit.3, b"soun") && !has(commit.3, b"vide"));
    // Windows needs the header of every fragment.
    assert!(has(commit.1, b"mfhd") && has(commit.3, b"mfhd"));

    let loaded = runtime.dispatch_media_and_tasks(media_event(&dom, "loaded", 0.0, 0.02));
    let append = loaded
        .outcome
        .media_actions
        .iter()
        .find_map(|action| match &action.command {
            ScriptMediaCommand::AppendAdaptive {
                video_bytes,
                audio_bytes,
                ..
            } => Some((video_bytes, audio_bytes)),
            _ => None,
        })
        .expect("the second piece never reached the decoder");
    assert_eq!(last_sample(append.0), [3, 3, 3]);
    assert_eq!(last_sample(append.1), [4, 4, 4]);
    runtime.dispatch_media_and_tasks(media_event(&dom, "appended", 0.0, 0.04));
    assert_eq!(output(&dom), "done;0.02;done;0.04;");
}

#[test]
fn a_buffer_with_both_tracks_waits_for_the_second_one_and_plays_what_both_have() {
    let (dom, mut runtime, outcome) = open(
        "let step = 0;
         buffer.addEventListener('updateend', () => {
            report(movie.buffered.length ? movie.buffered.end(0) : 'none');
            if (step++ === 0) buffer.appendBuffer(one(2, 0, [2, 2, 2]));
            if (step === 3) buffer.appendBuffer(one(1, 20, [3, 3, 3]));
         });
         buffer.appendBuffer(join(initialization, one(1, 0, [1, 1, 1])));
         movie.addEventListener('loadedmetadata', () => { step = 2; });",
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert!(outcome.media_actions.iter().any(|action| matches!(
        &action.command, ScriptMediaCommand::CommitAdaptive { video_bytes, audio_bytes, .. }
            if last_sample(video_bytes) == [1, 1, 1] && last_sample(audio_bytes) == [2, 2, 2]
    )));
    runtime.dispatch_media_and_tasks(media_event(&dom, "loaded", 0.0, 0.02));
    // Only video arrives now. It does not play before its audio is there.
    let mut appended = media_event(&dom, "appended", 0.0, 0.04);
    if let UserInputEvent::Media { buffered, .. } = &mut appended {
        *buffered = Some([[0.02, 0.04], [0.0, 0.0]]);
    }
    runtime.dispatch_media_and_tasks(appended);
    assert!(output(&dom).ends_with("0.02;"), "{}", output(&dom));
}

#[test]
fn a_header_from_before_an_abort_still_describes_both_tracks() {
    // Twitch's player appends the header, aborts and then appends media.
    let (_dom, _runtime, outcome) = open(
        "buffer.addEventListener('updateend', () => {
            buffer.abort();
            buffer.appendBuffer(both(0, [1, 1, 1], [2, 2, 2]));
         }, { once: true });
         buffer.appendBuffer(initialization);",
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert!(outcome.media_actions.iter().any(|action| matches!(
        &action.command, ScriptMediaCommand::CommitAdaptive { video_bytes, audio_bytes, .. }
            if last_sample(video_bytes) == [1, 1, 1] && last_sample(audio_bytes) == [2, 2, 2]
    )));
}

#[test]
fn a_plain_file_with_both_tracks_is_sent_whole() {
    // Without `mvex` no fragments follow, so there is nothing to split or to wait for.
    let (_dom, _runtime, outcome) = open(
        "const plain = join(box('ftyp', []), box('moov', box('mvhd', []),
            track(1, 'vide'), track(2, 'soun')), box('mdat', [1, 2, 3]));
         buffer.appendBuffer(plain);",
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert!(outcome.media_actions.iter().any(|action| matches!(
        &action.command, ScriptMediaCommand::Commit { bytes, .. } if has(bytes, &[1, 2, 3])
    )));
}
