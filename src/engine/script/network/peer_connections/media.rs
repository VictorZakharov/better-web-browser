//! The sound and pictures of connections. Sound is encoded and decoded here. Pictures go to the
//! contained media process as jobs, and what comes back continues here.
//!
//! Received media takes the path of captured media from there on, so every element and node that
//! shows a camera shows a peer as well.

mod audio;
mod picture;
mod sender;

use crate::renderer_protocol::{DocumentId, MediaCaptureFrame, MediaCaptureFrameKind};
use audio::{AudioDecoder, AudioEncoder};
use breeze_webrtc::{MediaFrame, Peer};
use sender::Sender;
use serde_json::Value;
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub(crate) const VIDEO_TRACK: u64 = 1;
pub(crate) const AUDIO_TRACK: u64 = 2;
/// Received pictures build on each other, so they wait longer before all of them are given up.
const MAX_UNITS_UNDER_WAY: usize = 30;
const KEY_FRAME_PAUSE: Duration = Duration::from_millis(500);
/// Received media starts here, because a frame has no time before zero.
const START_100NS: u64 = 10_000_000;

/// A sender or receiver: the connection and the transceiver.
pub(super) type End = (u32, u32);

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PeerVideoWork {
    Decode(Vec<u8>),
    Encode {
        width: u32,
        height: u32,
        bits_per_second: u32,
        key_frame: bool,
        nv12: Vec<u8>,
    },
    Close,
}

/// One picture for the media process.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PeerVideoJob {
    pub end: (u32, u32),
    /// Where the pictures of one direction of `end` belong.
    pub stream: u64,
    pub timestamp_100ns: u64,
    pub work: PeerVideoWork,
}

#[derive(Debug)]
pub(crate) enum PeerVideoOutcome {
    Nothing,
    Picture {
        width: u32,
        height: u32,
        nv12: Vec<u8>,
    },
    Encoded(Vec<u8>),
    Failed,
}

#[derive(Debug)]
pub(crate) struct PeerVideoResult {
    pub end: (u32, u32),
    pub encoder: bool,
    pub timestamp_100ns: u64,
    pub outcome: PeerVideoOutcome,
}

struct Receiver {
    /// The number under which script knows the track.
    frames: u64,
    arrived: bool,
    first_ticks: Option<u64>,
    sequence: u64,
    audio: Option<AudioDecoder>,
    under_way: usize,
    /// Decoding goes on with the next key frame.
    broken: bool,
    asked: Option<Instant>,
}

#[derive(Default)]
pub(super) struct Media {
    senders: HashMap<End, Sender>,
    receivers: HashMap<End, Receiver>,
    jobs: Vec<PeerVideoJob>,
    frames: Vec<PeerFrame>,
    under_way: usize,
}

/// Received media on its way to the page.
struct PeerFrame {
    id: u64,
    sequence: u64,
    timestamp_100ns: u64,
    kind: MediaCaptureFrameKind,
    width_or_rate: u32,
    height_or_frames: u32,
    stride_or_channels: u32,
    bytes: Vec<u8>,
}

impl PeerFrame {
    fn into_frame(self, document: DocumentId) -> MediaCaptureFrame {
        let video = self.kind == MediaCaptureFrameKind::VideoNv12;
        MediaCaptureFrame {
            document,
            request_id: self.id,
            track_id: if video { VIDEO_TRACK } else { AUDIO_TRACK },
            sequence: self.sequence,
            timestamp_100ns: self.timestamp_100ns,
            kind: self.kind,
            width_or_rate: self.width_or_rate,
            height_or_frames: self.height_or_frames,
            stride_or_channels: self.stride_or_channels,
            bytes: self.bytes,
        }
    }
}

fn stream((connection, transceiver): End, encoder: bool) -> u64 {
    u64::from(connection) << 32 | u64::from(transceiver & 0x7fff_ffff) << 1 | u64::from(encoder)
}

fn ticks(time_100ns: u64, clock: u64) -> u64 {
    (u128::from(time_100ns) * u128::from(clock) / 10_000_000) as u64
}

impl Media {
    /// Pictures that are with the media process, or about to go there.
    pub(super) fn is_waiting(&self) -> bool {
        self.under_way != 0
    }

    pub(super) fn take_jobs(&mut self) -> Vec<PeerVideoJob> {
        std::mem::take(&mut self.jobs)
    }

    pub(super) fn take_frames(&mut self, document: DocumentId) -> Vec<MediaCaptureFrame> {
        let frames = std::mem::take(&mut self.frames).into_iter();
        frames.map(|frame| frame.into_frame(document)).collect()
    }

    fn give(&mut self, end: End, encoder: bool, timestamp_100ns: u64, work: PeerVideoWork) {
        self.under_way += usize::from(work != PeerVideoWork::Close);
        self.jobs.push(PeerVideoJob {
            end,
            stream: stream(end, encoder),
            timestamp_100ns,
            work,
        });
    }

    pub(super) fn add_receiver(&mut self, end: End, frames: u32) {
        self.receivers.insert(
            end,
            Receiver {
                frames: frames.into(),
                arrived: false,
                first_ticks: None,
                sequence: 0,
                audio: None,
                under_way: 0,
                broken: true,
                asked: None,
            },
        );
    }

    pub(super) fn close(&mut self, connection: u32) {
        let senders = self.senders.keys().map(|end| (*end, true));
        let ends: Vec<_> = senders
            .chain(self.receivers.keys().map(|end| (*end, false)))
            .filter(|((own, _), _)| *own == connection)
            .collect();
        for (end, encoder) in ends {
            self.give(end, encoder, 0, PeerVideoWork::Close);
        }
        self.senders.retain(|(own, _), _| *own != connection);
        self.receivers.retain(|(own, _), _| *own != connection);
    }

    /// Decides what a sender sends from now on. Source 0 stands for nothing.
    pub(super) fn send_track(&mut self, end: End, source: u64, text: &str) {
        let value: Value = serde_json::from_str(text).unwrap_or_default();
        let previous = self.senders.remove(&end);
        let codec = value["codec"]["name"].as_str().unwrap_or_default();
        if source == 0 || codec.is_empty() {
            if previous.is_some_and(|sender| sender.video) {
                self.give(end, true, 0, PeerVideoWork::Close);
            }
            return;
        }
        let sender = Sender::new(source, codec, &value, previous);
        self.senders.insert(end, sender);
    }

    pub(super) fn want_key_frame(&mut self, end: End) {
        if let Some(sender) = self.senders.get_mut(&end) {
            sender.key_frame = true;
        }
    }

    /// Sends a captured frame wherever its track goes. Returns the connections that sent some.
    pub(super) fn offer(
        &mut self,
        now: Instant,
        peers: &mut HashMap<u32, Peer>,
        frame: &MediaCaptureFrame,
    ) -> Vec<u32> {
        let video = frame.kind == MediaCaptureFrameKind::VideoNv12;
        let mut sent = Vec::new();
        let mut jobs = Vec::new();
        for (end, sender) in &mut self.senders {
            if sender.source != frame.request_id || sender.video != video {
                continue;
            }
            let Some(peer) = peers.get_mut(&end.0) else {
                continue;
            };
            if video {
                let limit = peer.available_bits_per_second();
                if let Some((time, work)) = sender.picture(frame, limit) {
                    jobs.push((*end, time, work));
                }
                continue;
            }
            let packets = sender.sound(frame);
            for (ticks, data) in &packets {
                peer.send_frame(now, end.1, &sender.codec, *ticks, data);
            }
            if !packets.is_empty() && !sent.contains(&end.0) {
                sent.push(end.0);
            }
        }
        for (end, time, work) in jobs {
            self.give(end, true, time, work);
        }
        sent
    }

    /// Takes in what a connection received. Returns whether it is the first of its track.
    pub(super) fn receive(
        &mut self,
        now: Instant,
        peer: &mut Peer,
        end: End,
        frame: &MediaFrame,
    ) -> bool {
        let Some(receiver) = self.receivers.get_mut(&end) else {
            return false;
        };
        let clock = u64::from(frame.clock.max(1));
        let first = *receiver.first_ticks.get_or_insert(frame.ticks);
        let since = frame.ticks.saturating_sub(first);
        let timestamp_100ns =
            START_100NS + (u128::from(since) * 10_000_000 / u128::from(clock)) as u64;
        let arrived = !std::mem::replace(&mut receiver.arrived, true);
        if frame.codec.eq_ignore_ascii_case("H264") {
            // A gap breaks everything up to the next key frame.
            if receiver.under_way >= MAX_UNITS_UNDER_WAY || !frame.contiguous {
                receiver.broken = true;
            }
            if receiver.broken && is_key_frame(&frame.data) {
                receiver.broken = receiver.under_way >= MAX_UNITS_UNDER_WAY;
            }
            if receiver.broken {
                receiver.ask(now, peer, end.1);
            } else {
                receiver.under_way += 1;
                let work = PeerVideoWork::Decode(frame.data.to_vec());
                self.give(end, false, timestamp_100ns, work);
            }
            return arrived;
        }
        let kept = receiver
            .audio
            .take()
            .filter(|decoder| decoder.codec() == frame.codec);
        let Some(mut decoder) = kept.or_else(|| AudioDecoder::new(&frame.codec)) else {
            return arrived;
        };
        for packet in decoder.decode(since, &frame.data) {
            receiver.sequence += 1;
            self.frames.push(PeerFrame {
                id: receiver.frames,
                sequence: receiver.sequence,
                timestamp_100ns: START_100NS
                    + (u128::from(packet.ticks) * 10_000_000 / u128::from(clock)) as u64,
                kind: MediaCaptureFrameKind::AudioPcm16,
                width_or_rate: decoder.rate(),
                height_or_frames: packet.frames,
                stride_or_channels: decoder.channels(),
                bytes: packet.bytes,
            });
        }
        receiver.audio = Some(decoder);
        arrived
    }

    /// Goes on with what the media process answered. Returns whether the connection sent some.
    pub(super) fn finish(
        &mut self,
        now: Instant,
        peer: Option<&mut Peer>,
        result: PeerVideoResult,
    ) -> bool {
        self.under_way = self.under_way.saturating_sub(1);
        let end = result.end;
        if result.encoder {
            let Some(sender) = self.senders.get_mut(&end) else {
                return false;
            };
            sender.under_way = sender.under_way.saturating_sub(1);
            match (result.outcome, peer) {
                (PeerVideoOutcome::Encoded(data), Some(peer)) => {
                    let ticks = ticks(result.timestamp_100ns, 90_000);
                    peer.send_frame(now, end.1, &sender.codec, ticks, &data);
                    return true;
                }
                (PeerVideoOutcome::Failed, _) => sender.key_frame = true,
                _ => {}
            }
            return false;
        }
        let Some(receiver) = self.receivers.get_mut(&end) else {
            return false;
        };
        receiver.under_way = receiver.under_way.saturating_sub(1);
        match (result.outcome, peer) {
            (
                PeerVideoOutcome::Picture {
                    width,
                    height,
                    nv12,
                },
                _,
            ) => {
                receiver.sequence += 1;
                self.frames.push(PeerFrame {
                    id: receiver.frames,
                    sequence: receiver.sequence,
                    timestamp_100ns: result.timestamp_100ns,
                    kind: MediaCaptureFrameKind::VideoNv12,
                    width_or_rate: width,
                    height_or_frames: height,
                    stride_or_channels: width,
                    bytes: nv12,
                });
                false
            }
            (PeerVideoOutcome::Failed, Some(peer)) => {
                receiver.broken = true;
                receiver.ask(now, peer, end.1)
            }
            _ => false,
        }
    }
}

impl Receiver {
    /// Asks for a key frame, now and then until one comes.
    fn ask(&mut self, now: Instant, peer: &mut Peer, transceiver: u32) -> bool {
        let pausing = self
            .asked
            .is_some_and(|asked| now.duration_since(asked) < KEY_FRAME_PAUSE);
        if !pausing {
            self.asked = Some(now);
            peer.request_key_frame(now, transceiver);
        }
        !pausing
    }
}

/// Whether decoding can start with this access unit.
fn is_key_frame(unit: &[u8]) -> bool {
    unit.windows(4)
        .any(|window| window[..3] == [0, 0, 1] && window[3] & 0x1f == 5)
}
