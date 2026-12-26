//! One picture at a time of a live connection, in either direction. Unlike playback there is no
//! clock and no queue: the renderer decides when a picture is due.

use super::super::MediaProtocolError;
use crate::limits::{MAX_MEDIA_DURATION_100NS, MAX_MEDIA_ENCODED_BYTES};

/// The largest H.264 level 4 picture.
pub const MAX_LIVE_VIDEO_PIXELS: u32 = 1920 * 1088;
/// More than any picture that small compresses to.
pub const MAX_LIVE_VIDEO_PICTURE_BYTES: u64 = 4 * 1024 * 1024;
/// What one control message carries of a compressed picture.
pub const MAX_LIVE_VIDEO_CHUNK_BYTES: usize = 3 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveVideoWork {
    /// The data pipe brings an Annex B access unit.
    Decode,
    /// The data pipe brings tightly packed NV12.
    Encode {
        width: u32,
        height: u32,
        bits_per_second: u32,
        key_frame: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveVideoPicture {
    /// Also the identity of the data and of the resulting frame.
    pub request_id: u64,
    pub stream_id: u64,
    pub timestamp_100ns: u64,
    pub length: u64,
    pub work: LiveVideoWork,
}

impl LiveVideoPicture {
    pub fn validate(self) -> Result<Self, MediaProtocolError> {
        let valid = match self.work {
            LiveVideoWork::Decode => {
                self.length != 0 && self.length <= MAX_LIVE_VIDEO_PICTURE_BYTES
            }
            LiveVideoWork::Encode {
                width,
                height,
                bits_per_second,
                ..
            } => {
                let pixels = width.saturating_mul(height);
                width.is_multiple_of(2)
                    && height.is_multiple_of(2)
                    && (1..=MAX_LIVE_VIDEO_PIXELS).contains(&pixels)
                    && self.length == u64::from(pixels) * 3 / 2
                    && (10_000..=50_000_000).contains(&bits_per_second)
            }
        };
        (valid
            && self.request_id != 0
            && self.stream_id != 0
            && self.timestamp_100ns <= MAX_MEDIA_DURATION_100NS
            && self.length <= MAX_MEDIA_ENCODED_BYTES as u64)
            .then_some(self)
            .ok_or(MediaProtocolError::InvalidPayload("live video picture"))
    }
}

/// A part of a compressed picture. The last part completes the answer, and an empty picture says
/// that the encoder wants more input first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveVideoChunk {
    pub request_id: u64,
    pub key_frame: bool,
    pub last: bool,
    pub bytes: Vec<u8>,
}

impl LiveVideoChunk {
    pub fn validate(self) -> Result<Self, MediaProtocolError> {
        (self.request_id != 0
            && self.bytes.len() <= MAX_LIVE_VIDEO_CHUNK_BYTES
            && (self.last || !self.bytes.is_empty()))
        .then_some(self)
        .ok_or(MediaProtocolError::InvalidPayload("live video chunk"))
    }
}
