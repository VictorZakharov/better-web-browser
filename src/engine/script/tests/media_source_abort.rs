use super::*;

#[test]
fn abort_discards_partial_input_even_between_appends_and_preserves_buffered_frames() {
    let (dom, mut runtime, initial) = execute_media_source(
        r#"<video id="movie"></video><output></output><script>
        const source = new MediaSource();
        const box = (name, value) => new Uint8Array([0,0,0,9,...[...name].map(c => c.charCodeAt(0)),value]);
        const join = (...parts) => new Uint8Array(parts.flatMap(p => [...p]));
        const init = join(box('ftyp',0),box('moov',1));
        const media = n => join(box('moof',0),box('mdat',n));
        source.addEventListener('sourceopen', () => {
            const video = source.addSourceBuffer('video/mp4; codecs="avc1.4d401e"');
            const audio = source.addSourceBuffer('audio/mp4; codecs="mp4a.40.2"');
            let step = 0;
            video.addEventListener('updateend', () => {
                if (++step === 1) video.appendBuffer(join(box('moof',0),[0,0,0,64,109,100,97,116,1,2]));
                else if (step === 2) {
                    video.appendWindowStart = 10; video.appendWindowEnd = 20;
                    video.abort();
                    document.querySelector('output').textContent =
                        [video.appendWindowStart,video.appendWindowEnd,video.buffered.end(0)].join(':');
                    video.appendBuffer(media(99));
                }
            });
            video.appendBuffer(join(init,media(1)));
            audio.appendBuffer(join(init,media(2)));
        });
        movie.src = URL.createObjectURL(source);
    </script>"#,
    );
    assert!(initial.errors.is_empty());
    let result = runtime
        .dispatch_media_and_tasks(UserInputEvent::Media {
            target: dom.elements_named("video").next().unwrap(),
            request_id: 0,
            disposition: "loaded",
            current_time: 0.0,
            duration: 1.0,
            width: 320,
            height: 240,
            buffered: Some([[0.0, 1.0]; 2]),
        })
        .outcome;
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let bytes = result
        .media_actions
        .iter()
        .find_map(|action| match &action.command {
            ScriptMediaCommand::AppendAdaptive { video_bytes, .. } => Some(video_bytes),
            _ => None,
        })
        .expect("fresh segment must not be trapped behind the canceled partial mdat");
    assert_eq!(bytes.len(), 36);
    assert_eq!(*bytes.last().unwrap(), 99);
    assert_eq!(
        dom.elements_named("output").next().unwrap().text_content(),
        "0:Infinity:1"
    );
}

#[test]
fn abort_during_updatestart_cancels_the_old_append_and_removal_cannot_be_aborted() {
    let (dom, _, result) = execute_media_source(
        r#"<video id="movie"></video><output></output><script>
        const source = new MediaSource();
        source.addEventListener('sourceopen', () => {
            const video = source.addSourceBuffer('video/mp4; codecs="avc1.4d401e"');
            source.duration = 10;
            let events = [], updates = 0;
            video.addEventListener('updatestart', () => { events.push('start'); video.abort(); }, {once:true});
            video.addEventListener('abort', () => events.push('abort'));
            video.addEventListener('update', () => events.push('update'));
            video.addEventListener('updateend', () => {
                events.push('end');
                if (++updates === 1) {
                    video.remove(0, 1);
                    try { video.abort(); } catch (e) { events.push(e.name); }
                } else document.querySelector('output').textContent = events.join(',');
            });
            // Invalid bytes must never be parsed after the updatestart handler aborts.
            video.appendBuffer(new Uint8Array([0,0,0,1,0,0,0,0,255,255,255,255,255,255,255,255]));
        });
        movie.src = URL.createObjectURL(source);
    </script>"#,
    );
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    assert!(result.media_actions.is_empty());
    assert_eq!(
        dom.elements_named("output").next().unwrap().text_content(),
        "start,abort,end,InvalidStateError,update,end"
    );
}

/// hls.js removes old media right after it has appended the description of a live stream.
#[test]
fn removal_keeps_the_track_description_and_media_outside_the_range() {
    let (_, _, outcome) = execute_media_source(
        r#"<video id="movie"></video><script>
        const box = (kind, payload) => new Uint8Array([0, 0, 0, payload.length + 8,
            ...[...kind].map(character => character.charCodeAt(0)), ...payload]);
        const join = (...parts) => new Uint8Array(parts.flatMap(part => [...part]));
        const words = (...values) => values.flatMap(value =>
            [value >>> 24, value >>> 16 & 255, value >>> 8 & 255, value & 255]);
        // Times are in milliseconds, and a frame lasts 20 of them.
        const description = join(box('ftyp', []), box('moov', join(
            box('trak', join(box('tkhd', words(0, 0, 0, 1)), box('mdia', box('mdhd', words(0, 0, 0, 1000, 0, 0))))),
            box('mvex', box('trex', words(0, 1, 1, 20, 0, 0))))));
        const frame = (time, value) => join(box('moof', box('traf', join(
            box('tfhd', words(0x020000, 1)), box('tfdt', words(0, time)),
            box('trun', words(0x000001, 1, 0))))), box('mdat', [value]));
        const source = new MediaSource();
        source.addEventListener('sourceopen', () => {
            source.duration = 30;
            const audio = source.addSourceBuffer('audio/mp4; codecs="mp4a.40.2"');
            const video = source.addSourceBuffer('video/mp4; codecs="avc1.4d401e"');
            const steps = [
                () => audio.appendBuffer(description),
                () => audio.remove(0, 5),
                () => audio.appendBuffer(frame(1000, 5)),
                () => audio.remove(0, 5),
                () => audio.appendBuffer(frame(20000, 7)),
                () => audio.remove(0, 5),
                () => video.appendBuffer(join(description, frame(20000, 9)))
            ];
            audio.addEventListener('updateend', () => steps.shift()?.());
            steps.shift()();
        });
        movie.src = URL.createObjectURL(source);
    </script>"#,
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    let audio = outcome
        .media_actions
        .iter()
        .find_map(|action| match &action.command {
            ScriptMediaCommand::CommitAdaptive { audio_bytes, .. } => Some(audio_bytes),
            _ => None,
        })
        .expect("both tracks have media");
    assert_eq!(&audio[4..8], b"ftyp", "the description was removed");
    let media = audio.windows(4).filter(|kind| kind == b"mdat").count();
    assert_eq!((media, audio.last()), (1, Some(&7)));
}
