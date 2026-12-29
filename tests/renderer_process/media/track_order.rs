//! Players may append one track, wait for its `updateend`, and only then append the other one.

use super::*;
use std::time::Instant;

#[test]
fn audio_appended_first_as_video_mp4_plays_once_the_video_arrives() {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let mut launch = options();
    launch.enable_media = true;
    let mut session = RendererSession::launch(launch).unwrap();
    let document = better_web_browser::renderer_protocol::DocumentId::new(203).unwrap();
    let video = include_str!("../../fixtures/media/test-1s-video-fragmented.mp4.base64")
        .split_whitespace()
        .collect::<String>();
    let audio = include_str!("../../fixtures/media/test-1s-audio-fragmented.mp4.base64")
        .split_whitespace()
        .collect::<String>();
    // A `video/mp4` container that holds only audio is valid, and the Amazon IVS player uses it.
    let html = format!(
        r#"<!doctype html><video id="movie" muted width="320" height="240"></video><script>
        const bytes = text => Uint8Array.from(atob(text), c => c.charCodeAt(0));
        const source = new MediaSource();
        movie.addEventListener('error', () => console.log('unexpected media error'));
        movie.addEventListener('playing', () => console.log('playing:' + movie.videoWidth));
        source.addEventListener('sourceopen', () => {{
            const audio = source.addSourceBuffer('video/mp4;codecs="mp4a.40.2"');
            const video = source.addSourceBuffer('video/mp4;codecs="avc1.42E01E"');
            audio.addEventListener('updateend', () => video.appendBuffer(bytes('{video}')),
                {{once:true}});
            audio.appendBuffer(bytes('{audio}'));
        }});
        movie.src = URL.createObjectURL(source);
        movie.play();
    </script>"#
    )
    .into_bytes();
    session
        .load_document(
            document_start(document, html.len()),
            empty_document_state(),
            html,
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut console: Vec<String> = Vec::new();
    let mut pixels = false;
    while Instant::now() < deadline && !(pixels && console.iter().any(|line| is_playing(line))) {
        let runtime = match session.wait_for_event(Duration::from_secs(3)).unwrap() {
            RendererEvent::Presentation(presentation) => {
                session
                    .acknowledge_presentation(PresentationAcknowledgement {
                        document,
                        revision: presentation.revision,
                        presented: true,
                        controls_applied: true,
                    })
                    .unwrap();
                presentation.runtime
            }
            RendererEvent::RuntimeUpdate(update) => update.runtime,
            RendererEvent::VideoFrame(frame) => {
                pixels |= !frame.pixels.is_empty();
                continue;
            }
            RendererEvent::Diagnostic { .. } => continue,
            event => panic!("unexpected track-order event: {event:?}"),
        };
        console.extend(runtime.console.iter().cloned());
        assert!(
            !console.iter().any(|line| line.contains("unexpected")),
            "{console:?}"
        );
        run_scheduled_renderer_timer(&session, document, Some(20_000));
    }
    session.shutdown().unwrap();
    assert!(
        pixels && console.iter().any(|line| is_playing(line)),
        "pixels={pixels}: {console:?}"
    );
}

fn is_playing(line: &str) -> bool {
    line.contains("playing:320")
}
