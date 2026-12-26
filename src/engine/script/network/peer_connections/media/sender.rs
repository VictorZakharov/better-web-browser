//! What one sender takes of its track, and in which form.

use super::*;

/// Pictures of one stream that may be with the media process at once.
const MAX_PICTURES_UNDER_WAY: usize = 2;
/// The step from the last frame of one source to the first of the next.
const FRAME_100NS: i64 = 200_000;

pub(super) struct Sender {
    /// The capture or receiver whose track is sent.
    pub(super) source: u64,
    pub(super) video: bool,
    pub(super) codec: String,
    pub(super) enabled: bool,
    bits_per_second: Option<u32>,
    pictures_per_second: f64,
    scale_down: f64,
    maximum_pixels: u32,
    audio: Option<AudioEncoder>,
    pub(super) key_frame: bool,
    last_100ns: Option<u64>,
    pub(super) under_way: usize,
    /// What turns the times of the source into those of the stream, which go on from one source
    /// to the next.
    shift_100ns: Option<i64>,
    sent_100ns: u64,
}

/// The largest picture of an H.264 level, in pixels.
/// https://www.itu.int/rec/T-REC-H.264 table A-1
fn level_pixels(parameters: &str) -> u32 {
    let level = parameters
        .split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find(|(name, _)| name.eq_ignore_ascii_case("profile-level-id"))
        .and_then(|(_, id)| u32::from_str_radix(id, 16).ok())
        .map_or(10, |id| id & 0xff);
    256 * match level {
        ..11 => 99,
        11..=20 => 396,
        21 => 792,
        22..=30 => 1_620,
        31 => 3_600,
        32 => 5_120,
        // More than level 4 is more than the encoder is used for.
        _ => 8_160,
    }
}

impl Sender {
    /// `previous` is what the transceiver sent up to now.
    pub(super) fn new(source: u64, codec: &str, value: &Value, previous: Option<Self>) -> Self {
        let encoding = &value["encoding"];
        let positive = |name: &str| encoding[name].as_f64().filter(|value| *value > 0.0);
        let sent_100ns = previous.as_ref().map_or(0, |sender| sender.sent_100ns);
        let bits_per_second = positive("maxBitrate").map(|bits| bits as u32);
        let previous = previous.filter(|sender| sender.codec == codec && sender.source == source);
        let shift_100ns = previous.as_ref().and_then(|sender| sender.shift_100ns);
        let under_way = previous.as_ref().map_or(0, |sender| sender.under_way);
        Self {
            source,
            video: value["kind"] == "video",
            codec: codec.to_owned(),
            enabled: value["enabled"] != false,
            bits_per_second,
            pictures_per_second: positive("maxFramerate").unwrap_or(30.0).min(30.0),
            scale_down: positive("scaleResolutionDownBy").unwrap_or(1.0).max(1.0),
            maximum_pixels: level_pixels(value["peer"].as_str().unwrap_or_default()),
            key_frame: previous.is_none(),
            last_100ns: None,
            under_way,
            audio: previous
                .filter(|sender| sender.bits_per_second == bits_per_second)
                .and_then(|sender| sender.audio),
            shift_100ns,
            sent_100ns,
        }
    }

    /// When a frame belongs in the stream.
    fn time(&mut self, frame: &MediaCaptureFrame) -> u64 {
        let own = frame.timestamp_100ns as i64;
        let sent = self.sent_100ns as i64;
        let next = sent + FRAME_100NS;
        let shift = *self.shift_100ns.get_or_insert(match sent {
            0 => 0,
            _ => next - own,
        });
        let time = (own + shift).max(0);
        self.sent_100ns = time as u64;
        self.sent_100ns
    }

    pub(super) fn sound(&mut self, frame: &MediaCaptureFrame) -> Vec<(u64, Vec<u8>)> {
        if self.audio.is_none() {
            self.audio = AudioEncoder::new(&self.codec, self.bits_per_second);
        }
        let time = self.time(frame);
        let Some(encoder) = self.audio.as_mut() else {
            return Vec::new();
        };
        let silence;
        let bytes = if self.enabled {
            &frame.bytes
        } else {
            silence = vec![0; frame.bytes.len()];
            &silence
        };
        encoder.encode(time, frame.width_or_rate, frame.stride_or_channels, bytes)
    }

    pub(super) fn picture(
        &mut self,
        frame: &MediaCaptureFrame,
        available: u32,
    ) -> Option<(u64, PeerVideoWork)> {
        let pause = (9_000_000.0 / self.pictures_per_second) as u64;
        let early = self
            .last_100ns
            .is_some_and(|last| frame.timestamp_100ns.saturating_sub(last) < pause);
        if early || self.under_way >= MAX_PICTURES_UNDER_WAY {
            return None;
        }
        let (width, height) = picture::fit(
            (frame.width_or_rate, frame.height_or_frames),
            self.scale_down,
            self.maximum_pixels,
        );
        let nv12 = if self.enabled {
            picture::scale(
                &frame.bytes,
                (frame.width_or_rate, frame.height_or_frames),
                frame.stride_or_channels,
                (width, height),
            )?
        } else {
            picture::black(width, height)
        };
        self.last_100ns = Some(frame.timestamp_100ns);
        self.under_way += 1;
        // About a tenth of a bit for each pixel keeps text and faces sharp.
        let wanted = f64::from(width * height) * self.pictures_per_second * 0.09;
        let bits_per_second = (wanted as u32)
            .min(self.bits_per_second.unwrap_or(u32::MAX))
            .min(available)
            .clamp(50_000, 8_000_000);
        let work = PeerVideoWork::Encode {
            width,
            height,
            bits_per_second,
            key_frame: std::mem::take(&mut self.key_frame),
            nv12,
        };
        Some((self.time(frame), work))
    }
}
