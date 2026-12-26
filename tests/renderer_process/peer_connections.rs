//! Two connections in the contained renderer, with the test as the network between them. Keys,
//! ciphers and the video codec are the real ones, inside the real containers.

use super::support::*;
use better_web_browser::engine::DisplayItem;
use better_web_browser::renderer_process::{RendererEvent, RendererSession};
use better_web_browser::renderer_protocol::{
    DocumentId, MediaCaptureAction, MediaCaptureEvent, MediaCaptureFrame, MediaCaptureFrameKind,
    MediaCaptureUpdate, PeerDatagram, PeerSocket, PeerSocketCommand, PeerSocketEvent,
    PeerSocketOperation, RendererPresentation,
};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

const WIDTH: u32 = 320;
const HEIGHT: u32 = 240;

const PAGE: &str = r#"<!doctype html><video id="remote" autoplay muted></video><p id="state">waiting</p>
    <script>
      const a = new RTCPeerConnection(), b = new RTCPeerConnection(), done = new Set();
      const record = part => {
        done.add(part);
        state.textContent = (done.size === 4 ? 'done:' : 'so far:') + [...done].sort().join();
      };
      const fail = error => { state.textContent = 'error:' + error.message; };
      a.onicecandidate = ({candidate}) => b.addIceCandidate(candidate ?? undefined).catch(fail);
      b.onicecandidate = ({candidate}) => a.addIceCandidate(candidate ?? undefined).catch(fail);
      b.ontrack = ({track, streams: [stream]}) => {
        remote.srcObject = stream;
        track.onunmute = () => record(track.kind);
      };
      remote.onloadeddata = () => record(remote.videoWidth + 'x' + remote.videoHeight);
      b.ondatachannel = ({channel}) => {
        channel.onmessage = ({data}) => channel.send(data.toUpperCase());
      };
      navigator.mediaDevices.getUserMedia({video: true, audio: true}).then(async stream => {
        const channel = a.createDataChannel('chat');
        channel.onopen = () => channel.send('hello');
        channel.onmessage = ({data}) => record(data);
        for (const track of stream.getTracks()) a.addTrack(track, stream);
        await a.setLocalDescription();
        await b.setRemoteDescription(a.localDescription);
        await b.setLocalDescription();
        await a.setRemoteDescription(b.localDescription);
      }).catch(fail);
    </script>"#;

fn presentation_text(presentation: &RendererPresentation) -> String {
    presentation
        .layout
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Text { text, .. } => Some(&**text),
            _ => None,
        })
        .collect()
}

struct Network {
    carried: usize,
    addresses: HashMap<u32, SocketAddr>,
}

impl Network {
    fn carry(&mut self, session: &RendererSession, command: PeerSocketCommand) {
        let sink = session.peer_socket_sink(command.document);
        match command.operation {
            PeerSocketOperation::Open => {
                let port = 5000 + self.addresses.len() as u16;
                let address = SocketAddr::from(([192, 168, 7, 1], port));
                self.addresses.insert(command.connection, address);
                let socket = PeerSocket {
                    address,
                    name: None,
                };
                sink.try_send(command.connection, PeerSocketEvent::Opened(vec![socket]))
                    .unwrap();
            }
            PeerSocketOperation::Send(datagrams) => {
                for datagram in datagrams {
                    let to = self
                        .addresses
                        .iter()
                        .find(|(_, address)| **address == datagram.remote);
                    let Some((to, _)) = to else { continue };
                    let turned = PeerDatagram {
                        socket: datagram.remote,
                        remote: datagram.socket,
                        data: datagram.data,
                    };
                    self.carried += 1;
                    // A full queue loses datagrams, as a network does.
                    let _ = sink.try_send(*to, PeerSocketEvent::Received(vec![turned]));
                }
            }
            PeerSocketOperation::Resolve { .. } | PeerSocketOperation::Close => {}
        }
    }
}

fn picture(document: DocumentId, request_id: u64, sequence: u64) -> MediaCaptureFrame {
    let pixels = (WIDTH * HEIGHT) as usize;
    // A bright stripe moves over grey, so that pictures differ.
    let mut bytes = vec![128; pixels * 3 / 2];
    for row in bytes[..pixels].chunks_mut(WIDTH as usize) {
        let start = (sequence as usize * 8) % (WIDTH as usize - 32);
        row[start..start + 32].fill(220);
    }
    MediaCaptureFrame {
        document,
        request_id,
        track_id: 1,
        sequence,
        timestamp_100ns: sequence * 333_333,
        kind: MediaCaptureFrameKind::VideoNv12,
        width_or_rate: WIDTH,
        height_or_frames: HEIGHT,
        stride_or_channels: WIDTH,
        bytes,
    }
}

fn sound(document: DocumentId, request_id: u64, sequence: u64) -> MediaCaptureFrame {
    MediaCaptureFrame {
        document,
        request_id,
        track_id: 2,
        sequence,
        timestamp_100ns: sequence * 200_000,
        kind: MediaCaptureFrameKind::AudioPcm16,
        width_or_rate: 48_000,
        height_or_frames: 960,
        stride_or_channels: 1,
        bytes: vec![0; 1_920],
    }
}

#[test]
fn a_call_with_sound_pictures_and_messages_works_in_the_containers() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut launch = options();
    launch.enable_media = true;
    let session = RendererSession::launch(launch).expect("launch hidden renderer");
    let document = DocumentId::new(870).unwrap();
    session
        .load_document(
            document_start(document, PAGE.len()),
            empty_document_state(),
            PAGE.as_bytes().to_vec(),
        )
        .unwrap();
    let mut network = Network {
        carried: 0,
        addresses: HashMap::new(),
    };
    let mut capture = None;
    let mut timer: Option<Instant> = None;
    let mut last = Instant::now();
    let (mut pictures, mut sounds) = (0, 0);
    let started = Instant::now();
    let mut text = String::new();
    loop {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the call did not work; {text}, {} sockets, {} datagrams, {pictures} pictures",
            network.addresses.len(),
            network.carried,
        );
        if let Some((request_id, since)) = capture {
            let elapsed: Duration = Instant::now() - since;
            let sink = session.media_capture_sink(document);
            while u128::from(pictures) * 33 < elapsed.as_millis() {
                pictures += 1;
                let _ = sink.try_send_frame(picture(document, request_id, pictures));
            }
            while u128::from(sounds) * 20 < elapsed.as_millis() {
                sounds += 1;
                let _ = sink.try_send_frame(sound(document, request_id, sounds));
            }
        }
        if timer.is_some_and(|due| Instant::now() >= due) {
            timer = None;
            let elapsed = last.elapsed();
            last = Instant::now();
            session.advance_time(document, elapsed, 64).unwrap();
        }
        let Ok(event) = session.wait_for_event(Duration::from_millis(2)) else {
            continue;
        };
        let next = match event {
            RendererEvent::PeerSocketCommand(command) => {
                network.carry(&session, command);
                continue;
            }
            RendererEvent::MediaCaptureRequest(request) => {
                assert!(matches!(request.action, MediaCaptureAction::Start { .. }));
                let update = MediaCaptureUpdate {
                    document,
                    request_id: request.request_id,
                    event: MediaCaptureEvent::Started {
                        camera: true,
                        microphone: true,
                    },
                };
                let sink = session.media_capture_sink(document);
                sink.try_send_update(update).unwrap();
                capture = Some((request.request_id, Instant::now()));
                continue;
            }
            RendererEvent::Presentation(presentation) => {
                let errors = &presentation.runtime.errors;
                assert!(errors.is_empty(), "{errors:?}");
                text = presentation_text(&presentation);
                assert!(!text.contains("error:"), "{text}");
                acknowledge(&session, &presentation);
                if text.contains("done:320x240,HELLO,audio,video") {
                    return;
                }
                presentation.next_timer_micros
            }
            RendererEvent::RuntimeUpdate(update) => {
                let errors = &update.runtime.errors;
                assert!(errors.is_empty(), "{errors:?}");
                update.next_timer_micros
            }
            _ => continue,
        };
        timer = next.map(|micros| Instant::now() + Duration::from_micros(micros));
    }
}
