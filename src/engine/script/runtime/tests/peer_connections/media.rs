//! Sound and pictures between two connections. The test captures them and stands in for the
//! media process, whose own tests cover the coding of pictures.

use super::*;
use crate::engine::script::JsValue;
use crate::engine::script::network::peer_connections::{
    PeerVideoOutcome, PeerVideoResult, PeerVideoWork,
};
use crate::renderer_protocol::{
    DocumentId, MediaCaptureEvent, MediaCaptureFrame, MediaCaptureFrameKind, MediaCaptureUpdate,
};

const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;

#[derive(Default)]
struct Media {
    capture: u64,
    sequence: u64,
    /// The next picture that arrives cannot be decoded.
    break_one: bool,
    key_frames: usize,
    encoded: Vec<(u32, u32)>,
    heard: Vec<(u64, i16)>,
    seen: usize,
}

fn document() -> DocumentId {
    DocumentId::new(1).unwrap()
}

impl Media {
    fn start(page: &mut Page) -> Self {
        let capture = page.captures[0];
        let started = page
            .runtime
            .deliver_media_capture_update(MediaCaptureUpdate {
                document: document(),
                request_id: capture,
                event: MediaCaptureEvent::Started {
                    camera: true,
                    microphone: true,
                },
            });
        check(&started);
        Self {
            capture,
            ..Self::default()
        }
    }

    fn frame(
        &self,
        kind: MediaCaptureFrameKind,
        shape: [u32; 3],
        bytes: Vec<u8>,
    ) -> MediaCaptureFrame {
        MediaCaptureFrame {
            document: document(),
            request_id: self.capture,
            track_id: if kind == MediaCaptureFrameKind::VideoNv12 {
                1
            } else {
                2
            },
            sequence: self.sequence,
            timestamp_100ns: self.sequence * 100_000,
            kind,
            width_or_rate: shape[0],
            height_or_frames: shape[1],
            stride_or_channels: shape[2],
            bytes,
        }
    }

    /// Captures 10 ms and carries everything that comes of it.
    fn step(&mut self, page: &mut Page) {
        self.sequence += 1;
        let start = self.sequence as usize * 480;
        let tone = (start..start + 480)
            .map(|frame| ((frame as f64 * 0.0576).sin() * 12_000.0) as i16)
            .flat_map(i16::to_le_bytes)
            .collect();
        let sound = self.frame(MediaCaptureFrameKind::AudioPcm16, [48_000, 480, 1], tone);
        check(&page.runtime.offer_peer_frame(&sound));
        if self.sequence.is_multiple_of(4) {
            let picture = vec![90; (WIDTH * HEIGHT * 3 / 2) as usize];
            let picture = self.frame(
                MediaCaptureFrameKind::VideoNv12,
                [WIDTH, HEIGHT, WIDTH],
                picture,
            );
            check(&page.runtime.offer_peer_frame(&picture));
        }
        page.carry();
        self.code_pictures(page);
        for frame in page.runtime.take_peer_frames(document()) {
            frame.validate().unwrap();
            let outcome = if frame.kind == MediaCaptureFrameKind::AudioPcm16 {
                let loudest = frame.bytes.chunks_exact(2);
                let loudest =
                    loudest.map(|pair| i16::from_le_bytes([pair[0], pair[1]]).saturating_abs());
                self.heard.push((frame.request_id, loudest.max().unwrap()));
                page.runtime.deliver_media_capture_audio_frame(frame)
            } else {
                self.seen += 1;
                page.runtime.deliver_media_capture_frame_info(
                    frame.request_id,
                    frame.width_or_rate,
                    frame.height_or_frames,
                    frame.timestamp_100ns,
                )
            };
            check(&outcome);
        }
        check(&page.runtime.advance_time(Duration::from_millis(10), 100));
        std::thread::sleep(Duration::from_millis(2));
    }

    fn code_pictures(&mut self, page: &mut Page) {
        for job in page.runtime.take_peer_video_jobs() {
            assert!(job.work == PeerVideoWork::Close || page.runtime.waits_for_peer_video());
            let (encoder, outcome) = match job.work {
                PeerVideoWork::Close => continue,
                PeerVideoWork::Encode {
                    width,
                    height,
                    key_frame,
                    nv12,
                    ..
                } => {
                    assert_eq!(nv12.len() as u32, width * height * 3 / 2);
                    self.key_frames += usize::from(key_frame);
                    self.encoded.push((width, height));
                    let kind = if key_frame { 0x65 } else { 0x41 };
                    (
                        true,
                        PeerVideoOutcome::Encoded(vec![0, 0, 0, 1, kind, 0x88, 0x84, 0x21]),
                    )
                }
                PeerVideoWork::Decode(_) if std::mem::take(&mut self.break_one) => {
                    (false, PeerVideoOutcome::Failed)
                }
                PeerVideoWork::Decode(unit) => {
                    assert_eq!(unit[..4], [0, 0, 0, 1]);
                    let nv12 = vec![90; (WIDTH * HEIGHT * 3 / 2) as usize];
                    (
                        false,
                        PeerVideoOutcome::Picture {
                            width: WIDTH,
                            height: HEIGHT,
                            nv12,
                        },
                    )
                }
            };
            check(&page.runtime.deliver_peer_video(PeerVideoResult {
                end: job.end,
                encoder,
                timestamp_100ns: job.timestamp_100ns,
                outcome,
            }));
        }
    }

    fn until(&mut self, page: &mut Page, what: &str, done: impl Fn(&Self, &Page) -> bool) {
        for _ in 0..1_500 {
            if done(self, page) {
                return;
            }
            self.step(page);
        }
        panic!("never {what}; log: {:?}", page.attribute("data-log"));
    }
}

const CALL: &str = r#"
    const audio = document.createElement('audio'), video = document.createElement('video');
    let stream, sender;
    b.ontrack = ({track, streams: [remote], transceiver}) => {
        record(`${track.kind}:${track.muted}:${remote.id === stream.id}:${transceiver.mid}`);
        track.onunmute = () => record('unmute:' + track.kind);
        const element = track.kind === 'audio' ? audio : video;
        element.autoplay = true;
        for (const type of ['play', 'playing', 'loadedmetadata'])
            element['on' + type] = () => record(track.kind + ':' + type);
        element.srcObject = new MediaStream([track]);
    };
    navigator.mediaDevices.getUserMedia({audio: true, video: true}).then(async captured => {
        stream = captured;
        for (const track of stream.getTracks()) sender = a.addTrack(track, stream);
        await connect();
        note('called', a.getSenders().length);
    }).catch(error => record(error.stack));
"#;

fn run(page: &mut Page, script: &str) {
    let context = page.runtime.context.as_deref_mut().unwrap();
    let text = [JsValue::from(script.to_owned())];
    context.call_global("run", &text).unwrap();
    context.run_jobs().unwrap();
}

#[test]
fn a_call_carries_sound_and_pictures_to_the_elements() {
    let mut page = Page::load(&format!("{PAIR}{CALL}"));
    let mut media = Media::start(&mut page);
    media.until(&mut page, "seen and heard", |media, page| {
        let log = page.attribute("data-log").unwrap_or_default();
        media.seen > 3 && media.heard.len() > 20 && log.contains("audio:playing")
    });
    let log = page.attribute("data-log").unwrap();
    for part in [
        "audio:true:true:0",
        "video:true:true:1",
        "unmute:audio",
        "unmute:video",
        "video:loadedmetadata",
        "video:playing",
    ] {
        assert!(log.contains(part), "{part} is missing: {log}");
    }
    let (track, loudest) = *media.heard.last().unwrap();
    assert!((8_000..16_000).contains(&loudest), "{loudest}");
    assert_eq!(page.runtime.stream_audio_gain(track), 1.0);
    run(&mut page, "audio.volume = 0.25");
    assert_eq!(page.runtime.stream_audio_gain(track), 0.25);
    run(&mut page, "audio.pause()");
    assert_eq!(page.runtime.stream_audio_gain(track), 0.0);
    run(
        &mut page,
        "audio.play(); audio.volume = 1; b.getReceivers()[0].track.enabled = false",
    );
    assert_eq!(page.runtime.stream_audio_gain(track), 0.0);

    // A disabled track goes on as silence, a stopped one ends.
    run(&mut page, "stream.getAudioTracks()[0].enabled = false");
    media.until(&mut page, "silent", |media, _| {
        media.heard.last().unwrap().1 < 100
    });
    run(&mut page, "stream.getAudioTracks()[0].stop()");
    for _ in 0..20 {
        media.step(&mut page);
    }
    let heard = media.heard.len();
    for _ in 0..20 {
        media.step(&mut page);
    }
    assert_eq!(media.heard.len(), heard);
    run(&mut page, "a.close(); b.close()");
    media.step(&mut page);
    assert!(!page.runtime.waits_for_peer_video());
}

#[test]
fn pictures_recover_after_a_loss_and_follow_the_parameters() {
    let mut page = Page::load(&format!("{PAIR}{CALL}"));
    let mut media = Media::start(&mut page);
    media.until(&mut page, "seen", |media, _| media.seen > 3);
    assert_eq!(media.key_frames, 1);
    media.break_one = true;
    media.until(&mut page, "asked for a key frame", |media, _| {
        media.key_frames == 2
    });
    let seen = media.seen;
    media.until(&mut page, "seen again", |media, _| media.seen > seen + 2);

    run(
        &mut page,
        "{ const parameters = sender.getParameters(); parameters.encodings[0].active = false;
        sender.setParameters(parameters); }",
    );
    let encoded = media.encoded.len();
    for _ in 0..20 {
        media.step(&mut page);
    }
    assert!(media.encoded.len() <= encoded + 1);
}

#[test]
fn the_transport_shows_its_candidates() {
    let mut page = Page::load(&format!(
        "{PAIR}{}",
        r#"
        a.createDataChannel('');
        connect().then(() => {
            const ice = a.sctp.transport.iceTransport;
            ice.onselectedcandidatepairchange = () => {
                const {local, remote} = ice.getSelectedCandidatePair();
                note('pair', [local.port, remote.port, local.sdpMid, ice.role,
                    ice.getLocalParameters().usernameFragment === local.usernameFragment,
                    ice.getRemoteCandidates().length, ice.getRemoteParameters().password.length > 20].join());
            };
        }).catch(error => note('pair', error.stack));
        "#
    ));
    assert_eq!(
        page.wait("data-pair"),
        "5000,5001,0,controlling,true,1,true"
    );
}
