use super::support::*;
use better_web_browser::engine::DisplayItem;
use better_web_browser::renderer_process::RendererEvent;
use better_web_browser::renderer_protocol::{
    FetchResponseHead, FetchResponseResult, FetchResponseType, PresentationAcknowledgement,
    ResourceDestination, TransferChunk,
};
use std::time::Duration;
#[path = "media/audio_only.rs"]
mod audio_only;
#[path = "media/cadence.rs"]
mod cadence;
#[path = "media/command_burst.rs"]
mod command_burst;
#[path = "media/failure.rs"]
mod failure;
#[path = "media/flac_source.rs"]
mod flac_source;
#[path = "media/m4a_alias.rs"]
mod m4a_alias;
#[path = "media/seeking.rs"]
mod seeking;
#[path = "media/source_fallback.rs"]
mod source_fallback;
#[path = "media/source_replacement.rs"]
mod source_replacement;
#[path = "media/starvation.rs"]
mod starvation;
#[path = "media/track_order.rs"]
mod track_order;
#[path = "media/video_only.rs"]
mod video_only;
#[path = "media/web_audio.rs"]
mod web_audio;

#[test]
fn contained_renderer_decodes_and_presents_video_without_browser_frame_ownership() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut launch = options();
    launch.enable_media = true;
    launch.unresponsive_timeout = Duration::from_millis(500);
    let mut session = RendererSession::launch(launch).expect("launch renderer and media worker");
    let document = better_web_browser::renderer_protocol::DocumentId::new(190).unwrap();
    let html = r#"<!doctype html><title>video</title>
        <video id="movie" src="/test.mp4" width="320" height="180" muted></video>
        <output id="state">waiting</output><script>
            movie.addEventListener('loadeddata', () => {
                movie.play().then(() => {
                    movie.volume = 0.25;
                    movie.muted = true;
                    movie.currentTime = 0.5;
                });
            });
            movie.addEventListener('seeked', () => {
                state.textContent = 'seeked:' + movie.currentTime.toFixed(1);
            });
        </script>"#;
    let body = html.as_bytes().to_vec();
    session
        .load_document(
            document_start(document, body.len()),
            empty_document_state(),
            body,
        )
        .unwrap();

    let mut request = None;
    let mut initial = None;
    while request.is_none() || initial.is_none() {
        match session.wait_for_event(Duration::from_secs(5)).unwrap() {
            RendererEvent::FetchBatch {
                document: actual,
                requests,
            } if actual == document => {
                assert_eq!(requests.len(), 1);
                let candidate = requests.into_iter().next().unwrap();
                assert_eq!(candidate.head.destination, ResourceDestination::Video);
                request = Some(candidate);
            }
            RendererEvent::Presentation(presentation) if presentation.document == document => {
                initial = Some(presentation);
            }
            RendererEvent::Diagnostic { .. } => {}
            event => panic!("unexpected renderer event before video response: {event:?}"),
        }
    }
    let initial = initial.unwrap();
    session
        .acknowledge_presentation(PresentationAcknowledgement {
            document,
            revision: initial.revision,
            presented: true,
            controls_applied: true,
        })
        .unwrap();

    let request = request.unwrap();
    let request_id = request.head.request_id;
    let bytes = decode_base64(include_str!("../fixtures/media/test-1s.mp4.base64"));
    let sink = session.fetch_response_sink(document);
    sink.start(FetchResponseHead {
        request_id,
        result: FetchResponseResult::Success {
            response_type: FetchResponseType::Basic,
            urls: vec![request.head.url],
            status: 200,
            headers: vec![
                ("content-type".into(), "video/mp4".into()),
                ("content-length".into(), bytes.len().to_string()),
            ],
        },
    })
    .unwrap();
    for (index, chunk) in bytes.chunks(64 * 1024).enumerate() {
        sink.chunk(TransferChunk {
            transfer_id: request_id,
            offset: (index * 64 * 1024) as u32,
            bytes: chunk.to_vec(),
        })
        .unwrap();
    }
    sink.end(request_id, bytes.len() as u32).unwrap();

    let rendered = loop {
        match session.wait_for_event(Duration::from_secs(10)).unwrap() {
            RendererEvent::Presentation(presentation) if presentation.document == document => {
                if presentation
                    .images
                    .iter()
                    .any(|image| image.url.starts_with("breeze-internal:media-frame:"))
                {
                    break presentation;
                }
                session
                    .acknowledge_presentation(PresentationAcknowledgement {
                        document,
                        revision: presentation.revision,
                        presented: true,
                        controls_applied: true,
                    })
                    .unwrap();
                run_scheduled_renderer_timer(&session, document, presentation.next_timer_micros);
            }
            RendererEvent::RuntimeUpdate(update) if update.document == document => {
                run_scheduled_renderer_timer(&session, document, update.next_timer_micros);
            }
            RendererEvent::Diagnostic { .. } | RendererEvent::VideoFrame(_) => {}
            event => panic!("unexpected renderer event while decoding video: {event:?}"),
        }
    };
    let frame = rendered
        .images
        .iter()
        .find(|image| image.url.starts_with("breeze-internal:media-frame:"))
        .unwrap();
    assert_eq!((frame.image.width, frame.image.height), (320, 240));
    let first_pixels = frame.image.bgra.clone();
    assert!(rendered.layout.items.iter().any(|item| {
        matches!(
            item,
            DisplayItem::Image { url, .. }
                if url.starts_with("breeze-internal:media-frame:")
        )
    }));
    session
        .acknowledge_presentation(PresentationAcknowledgement {
            document,
            revision: rendered.revision,
            presented: true,
            controls_applied: true,
        })
        .unwrap();
    std::thread::sleep(Duration::from_millis(250));
    session
        .advance_time(document, Duration::ZERO, 2)
        .expect("poll the worker-owned audio clock and advance video presentation");
    let mut seek_settled =
        rendered.layout.items.iter().any(
            |item| matches!(item, DisplayItem::Text { text, .. } if text.contains("seeked:0.5")),
        );
    let advanced_pixels = loop {
        match session.wait_for_event(Duration::from_secs(5)).unwrap() {
            RendererEvent::Presentation(presentation) if presentation.document == document => {
                seek_settled |= presentation.layout.items.iter().any(|item| {
                    matches!(item, DisplayItem::Text { text, .. } if text.contains("seeked:0.5"))
                });
            }
            RendererEvent::VideoFrame(update) if update.identity.document == document => {
                assert_eq!((update.identity.width, update.identity.height), (320, 240));
                break update.pixels;
            }
            RendererEvent::Diagnostic { .. } | RendererEvent::RuntimeUpdate(_) => {}
            event => panic!("unexpected renderer event while advancing video: {event:?}"),
        }
    };
    assert_ne!(
        advanced_pixels, first_pixels,
        "video presentation did not advance"
    );
    assert!(
        seek_settled,
        "the acknowledged play(), live volume, and seek lifecycle did not settle"
    );
    session
        .shutdown()
        .expect("shutdown contained playback pair");
}

#[test]
fn contained_renderer_decodes_media_source_object_url_video() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut launch = options();
    launch.enable_media = true;
    launch.unresponsive_timeout = Duration::from_millis(500);
    let mut session = RendererSession::launch(launch).expect("launch renderer and media worker");
    let document = better_web_browser::renderer_protocol::DocumentId::new(191).unwrap();
    let media_base64 = include_str!("../fixtures/media/test-1s.mp4.base64")
        .chars()
        .filter(|character| !character.is_ascii_whitespace())
        .collect::<String>();
    let html = format!(
        r#"<!doctype html><title>mse video</title>
        <video id="movie" width="320" height="180" muted></video>
        <output id="state">waiting</output><script>
            const source = new MediaSource();
            let buffer;
            let sourceOpenCount = 0;
            source.addEventListener('sourceopen', () => sourceOpenCount++);
            source.addEventListener('sourceopen', () => {{
                buffer = source.addSourceBuffer(
                    'video/mp4; codecs="avc1.42E01E,mp4a.40.2"'
                );
                buffer.addEventListener('updateend', () => source.endOfStream(), {{ once: true }});
                const binary = atob('{media_base64}');
                const bytes = Uint8Array.from(binary, value => value.charCodeAt(0));
                buffer.appendBuffer(bytes);
            }}, {{ once: true }});
            source.addEventListener('sourceended', () => {{
                movie.play().then(() => {{
                    const beforeEnd = buffer.buffered.end(0);
                    movie.currentTime = 0.5;
                    buffer.addEventListener('updateend', () => {{
                        state.textContent = [
                            'mse-ready', buffer.buffered.start(0).toFixed(2),
                            buffer.buffered.end(0).toFixed(2),
                            movie.buffered.start(0).toFixed(2),
                            movie.buffered.end(0).toFixed(2),
                            beforeEnd.toFixed(2), source.readyState,
                            sourceOpenCount, movie.currentTime.toFixed(1)
                        ].join(':');
                    }}, {{ once: true }});
                    buffer.remove(0, 0.25);
                }});
            }});
            movie.src = URL.createObjectURL(source);
        </script>"#
    );
    let body = html.into_bytes();
    session
        .load_document(
            document_start(document, body.len()),
            empty_document_state(),
            body,
        )
        .unwrap();

    let rendered = loop {
        match session.wait_for_event(Duration::from_secs(10)).unwrap() {
            RendererEvent::Presentation(presentation) if presentation.document == document => {
                let has_media_frame = presentation
                    .images
                    .iter()
                    .any(|image| image.url.starts_with("breeze-internal:media-frame:"));
                let lifecycle_settled = presentation.layout.items.iter().any(|item| {
                    matches!(item, DisplayItem::Text { text, .. }
                        if text.contains("mse-ready:0.25:") && text.contains(":open:2:0.5"))
                });
                if has_media_frame && lifecycle_settled {
                    break presentation;
                }
                session
                    .acknowledge_presentation(PresentationAcknowledgement {
                        document,
                        revision: presentation.revision,
                        presented: true,
                        controls_applied: true,
                    })
                    .unwrap();
                run_scheduled_renderer_timer(&session, document, presentation.next_timer_micros);
            }
            RendererEvent::RuntimeUpdate(update) if update.document == document => {
                run_scheduled_renderer_timer(&session, document, update.next_timer_micros);
            }
            RendererEvent::Diagnostic { .. } | RendererEvent::VideoFrame(_) => {}
            event => panic!("unexpected renderer event while decoding MSE video: {event:?}"),
        }
    };
    assert!(rendered.layout.items.iter().any(|item| {
        matches!(
            item,
            DisplayItem::Image { url, .. }
                if url.starts_with("breeze-internal:media-frame:")
        )
    }));
    assert!(
        rendered.layout.items.iter().any(|item| {
            matches!(item, DisplayItem::Text { text, .. }
                if text.contains("mse-ready:0.25:") && text.contains(":open:2:0.5"))
        }),
        "MediaSource play/seek/range-eviction lifecycle did not settle"
    );
    let media = rendered
        .runtime
        .media
        .as_ref()
        .expect("media runtime report");
    assert!(media.active && media.playing);
    assert!(media.current_time_100ns >= 5_000_000);
    assert_eq!(
        media.mime_type,
        "video/mp4; codecs=\"avc1.42E01E,mp4a.40.2\""
    );
    assert!(media.encoded_queue_bytes <= media.encoded_queue_limit_bytes);
    assert_eq!(media.decoded_frame_queue_depth, 0);
    assert_eq!(media.decoded_frame_queue_limit, 1);
    assert_eq!(media.failure, None);
    session
        .shutdown()
        .expect("shutdown contained MSE playback pair");
}

#[test]
fn initial_script_media_action_for_removed_element_is_cancelled() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut launch = options();
    launch.enable_media = true;
    let mut session = RendererSession::launch(launch).expect("launch renderer and media worker");
    let document = better_web_browser::renderer_protocol::DocumentId::new(192).unwrap();
    let html = br#"<!doctype html><title>retired video</title><output id="state">waiting</output>
        <script>
            const video = document.createElement('video');
            document.body.append(video);
            video.play();
            video.remove();
            state.textContent = 'survived';
        </script>"#;
    session
        .load_document(
            document_start(document, html.len()),
            empty_document_state(),
            html.to_vec(),
        )
        .unwrap();
    let presentation = loop {
        match session.wait_for_event(Duration::from_secs(5)).unwrap() {
            RendererEvent::Presentation(presentation) if presentation.document == document => {
                break presentation;
            }
            RendererEvent::Diagnostic { .. } | RendererEvent::RuntimeUpdate(_) => {}
            event => panic!("unexpected retired-media event: {event:?}"),
        }
    };
    assert!(presentation.layout.items.iter().any(|item| {
        matches!(item, DisplayItem::Text { text, .. } if text.contains("survived"))
    }));
    session.shutdown().expect("shutdown renderer");
}

fn decode_base64(input: &str) -> Vec<u8> {
    let mut output = Vec::with_capacity(input.len() / 4 * 3);
    let mut quartet = [0_u8; 4];
    let mut count = 0;
    for byte in input.bytes().filter(|byte| !byte.is_ascii_whitespace()) {
        quartet[count] = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => 64,
            _ => panic!("invalid base64 fixture byte"),
        };
        count += 1;
        if count == 4 {
            output.push((quartet[0] << 2) | (quartet[1] >> 4));
            if quartet[2] != 64 {
                output.push((quartet[1] << 4) | (quartet[2] >> 2));
            }
            if quartet[3] != 64 {
                output.push((quartet[2] << 6) | quartet[3]);
            }
            count = 0;
        }
    }
    assert_eq!(count, 0, "truncated base64 fixture");
    output
}
