use super::media_source_segments::{MediaTaskTestRuntime, execute_media_source};
use super::*;

#[test]
fn media_readiness_tracks_contiguous_buffer_and_queues_transition_events_once() {
    let (dom, mut runtime, outcome) = execute_media_source(
        r#"
        <video></video><output></output><script>
        const movie = document.querySelector('video'), source = new MediaSource();
        let canplay = 0, through = 0;
        const record = () => document.querySelector('output').textContent =
            [movie.readyState, canplay, through].join(':');
        movie.addEventListener('canplay', () => { canplay++; record(); });
        movie.addEventListener('canplaythrough', () => { through++; record(); });
        movie.addEventListener('timeupdate', record);
        source.addEventListener('sourceopen', () => {
            source.addSourceBuffer('video/mp4; codecs="avc1.4d401e, mp4a.40.2"');
            source.duration = 100;
        });
        movie.src = URL.createObjectURL(source);
        </script>"#,
    );
    assert!(outcome.errors.is_empty());
    for (disposition, current_time, duration, expected) in [
        ("loaded", 0.0, 10.0, "4:1:1"),
        ("time", 1.0, 10.0, "4:1:1"),
        ("time", 8.0, 10.0, "3:1:1"),
        ("time", 10.0, 10.0, "2:1:1"),
        ("appended", 10.0, 20.0, "4:2:2"),
    ] {
        let result = runtime.dispatch_media_and_tasks(UserInputEvent::Media {
            target: dom.elements_named("video").next().unwrap(),
            request_id: 0,
            disposition,
            current_time,
            duration,
            width: 320,
            height: 240,
            buffered: None,
        });
        assert!(
            result.outcome.errors.is_empty(),
            "{:?}",
            result.outcome.errors
        );
        assert_eq!(
            dom.elements_named("output").next().unwrap().text_content(),
            expected
        );
    }
}

#[test]
fn media_source_opens_from_the_first_usable_source_child() {
    let (dom, mut runtime, outcome) = execute_media_source(
        r#"
        <video></video><output></output><script>
        const movie = document.querySelector('video'), source = new MediaSource();
        const add = (src, type) => {
            const child = document.createElement('source');
            child.src = src; child.type = type; movie.append(child);
        };
        const url = URL.createObjectURL(source);
        add('/movie.xyz', 'video/unknown');
        add(url, '');
        source.addEventListener('sourceopen', () => {
            document.querySelector('output').textContent =
                [source.readyState, movie.currentSrc === url, movie.hasAttribute('src')].join(':');
        });
        movie.load();
        </script>"#,
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    let outcome = runtime.advance_time(std::time::Duration::from_millis(20), 16);
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(
        dom.elements_named("output").next().unwrap().text_content(),
        "open:true:false"
    );
}

#[test]
fn media_source_confirms_the_first_track_before_the_second_is_appended() {
    let (dom, mut runtime, outcome) = execute_media_source(
        r#"
        <video></video><output></output><script>
        const movie = document.querySelector('video'), source = new MediaSource(), seen = [];
        const media = value => new Uint8Array([0, 0, 0, 9, 109, 100, 97, 116, value]);
        source.addEventListener('sourceopen', () => {
            const audio = source.addSourceBuffer('audio/mp4; codecs="mp4a.40.2"');
            const video = source.addSourceBuffer('video/mp4; codecs="avc1.4d401e"');
            audio.addEventListener('updateend', () => {
                seen.push('audio', audio.buffered.length);
                // Resetting the parser keeps the audio that was already accepted.
                audio.abort();
                if (!video.updating) video.appendBuffer(media(2));
                document.querySelector('output').textContent = seen.join(':');
            });
            audio.appendBuffer(media(1));
        });
        movie.src = URL.createObjectURL(source);
        </script>"#,
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    let mut actions = outcome.media_actions;
    let later = runtime.advance_time(std::time::Duration::from_millis(20), 32);
    assert!(later.errors.is_empty(), "{:?}", later.errors);
    actions.extend(later.media_actions);
    assert_eq!(
        dom.elements_named("output").next().unwrap().text_content(),
        "audio:0"
    );
    let committed = actions.iter().find_map(|action| match &action.command {
        ScriptMediaCommand::CommitAdaptive {
            video_bytes,
            audio_bytes,
            ..
        } => Some((video_bytes, audio_bytes)),
        _ => None,
    });
    let (video, audio) = committed.expect("both tracks were not committed together");
    assert_eq!((video.last(), audio.last()), (Some(&2), Some(&1)));
}

#[test]
fn media_source_ranges_bridge_only_gaps_shorter_than_two_frames() {
    let (dom, mut runtime, outcome) = execute_media_source(
        r#"
        <video></video><output></output><script>
        const movie = document.querySelector('video'), source = new MediaSource();
        let audio;
        source.addEventListener('sourceopen', () => {
            source.addSourceBuffer('video/mp4; codecs="avc1.4d401e"');
            audio = source.addSourceBuffer('audio/mp4; codecs="mp4a.40.2"');
        });
        const show = () => document.querySelector('output').textContent =
            Array.from({ length: audio.buffered.length },
                (_, index) => audio.buffered.start(index) + '-' + audio.buffered.end(index)).join();
        movie.src = URL.createObjectURL(source);
        </script>"#,
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    let script = ScriptInput {
        source_url: "https://example.com/#show".into(),
        code: "show()".into(),
        node: dom.elements_named("script").next().unwrap(),
        kind: ScriptKind::Classic,
        fetch_options: ScriptFetchOptions::for_kind(ScriptKind::Classic),
        finish_lifecycle: false,
    };
    for (disposition, audio) in [
        ("loaded", [0.0, 1.0]),
        ("appended", [1.017, 2.0]),
        ("appended", [2.2, 3.0]),
    ] {
        let result = runtime.dispatch_media_and_tasks(UserInputEvent::Media {
            target: dom.elements_named("video").next().unwrap(),
            request_id: 0,
            disposition,
            current_time: 0.0,
            duration: 3.0,
            width: 320,
            height: 240,
            buffered: Some([[0.0, 3.0], audio]),
        });
        assert!(result.outcome.errors.is_empty());
    }
    let shown = runtime.execute_additional_with_loader(&[script], None);
    assert!(shown.errors.is_empty(), "{:?}", shown.errors);
    assert_eq!(
        dom.elements_named("output").next().unwrap().text_content(),
        "0-2,2.2-3"
    );
}

/// Browsers send `timeupdate` about four times a second, however often the clock is read.
/// https://html.spec.whatwg.org/multipage/media.html#time-marches-on
#[test]
fn frequent_clock_reports_move_the_position_without_flooding_the_page() {
    let (dom, mut runtime, outcome) = execute_media_source(
        r#"
        <video></video><output></output><script>
        const movie = document.querySelector('video'), source = new MediaSource(), seen = [];
        movie.addEventListener('timeupdate', () => {
            seen.push(movie.currentTime);
            document.querySelector('output').textContent = seen.join();
        });
        source.addEventListener('sourceopen', () => {
            source.addSourceBuffer('video/mp4; codecs="avc1.4d401e, mp4a.40.2"');
        });
        movie.src = URL.createObjectURL(source);
        </script>"#,
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    let mut send = |disposition, current_time| {
        let result = runtime.dispatch_media_and_tasks(UserInputEvent::Media {
            target: dom.elements_named("video").next().unwrap(),
            request_id: 0,
            disposition,
            current_time,
            duration: 100.0,
            width: 320,
            height: 240,
            buffered: None,
        });
        assert!(result.outcome.errors.is_empty());
    };
    send("loaded", 0.0);
    for step in 0..=64 {
        send("time", f64::from(step) / 64.0);
    }
    // A step back, as after a loop, is news at once.
    send("time", 0.5);
    let output = dom.elements_named("output").next().unwrap();
    assert_eq!(output.text_content(), "0,0.25,0.5,0.75,1,0.5");

    send("time", 0.625);
    let position = runtime.execute_additional_with_loader(
        &[ScriptInput {
            source_url: "https://example.com/#position".into(),
            code: "document.querySelector('output').textContent = movie.currentTime".into(),
            node: dom.elements_named("script").next().unwrap(),
            kind: ScriptKind::Classic,
            fetch_options: ScriptFetchOptions::for_kind(ScriptKind::Classic),
            finish_lifecycle: false,
        }],
        None,
    );
    assert!(position.errors.is_empty(), "{:?}", position.errors);
    assert_eq!(output.text_content(), "0.625");
}

/// Rumble's player sets its source from a timer that it queued before the element's events.
#[test]
fn events_of_the_element_wait_for_timers_that_were_queued_before_them() {
    let (dom, mut runtime, outcome) = execute_media_source(
        r#"
        <video></video><output></output><script>
        const movie = document.querySelector('video'), seen = [];
        const record = name => {
            seen.push(name);
            document.querySelector('output').textContent = seen.join();
        };
        movie.addEventListener('loadstart', () => record('loadstart'));
        setTimeout(() => record('timer'), 0);
        movie.src = URL.createObjectURL(new MediaSource());
        </script>"#,
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    let outcome = runtime.advance_time(std::time::Duration::from_millis(20), 16);
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(
        dom.elements_named("output").next().unwrap().text_content(),
        "timer,loadstart"
    );
}
