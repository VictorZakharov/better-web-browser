//! Bounded, pointer-free messages for the browser/media-worker boundary.
//!
//! This protocol deliberately has distinct magic, version, session identity, tags, and payload
//! limits from renderer IPC. Media workers never deserialize Rust object graphs or receive URLs,
//! credentials, request headers, or native pointers. Encoded and decoded media use separate data
//! pipes; small graph PCM chunks are bounded inline.

mod buffered;
mod codec;
mod decode_report;
mod types;

pub use crate::media_frame_protocol::{MediaPixelFormat, MediaVideoFrameMetadata};
pub use buffered::MediaBufferedExtent;
pub use codec::{MediaFrameReader, MediaFrameWriter, MediaProtocolError};
pub use decode_report::MediaDecodeReport;
pub use types::{
    BrowserMediaMessage, GraphPcmFormat, GraphPcmHealth, GraphPcmStatus, MediaCapabilityReport,
    MediaCodecFamily, MediaLimits, MediaPlaybackState, MediaRestrictionReport, MediaSessionId,
    MediaTestCommand, STREAM_PCM_CONTEXT, WorkerMediaMessage,
};
pub(crate) use types::{
    LiveVideoChunk, LiveVideoPicture, LiveVideoWork, MAX_GRAPH_PCM_FRAMES,
    MAX_LIVE_VIDEO_CHUNK_BYTES, MAX_LIVE_VIDEO_PICTURE_BYTES, MAX_LIVE_VIDEO_PIXELS,
};

pub use crate::renderer_protocol::{ContainmentReport, Nonce};

pub const MEDIA_MAGIC: [u8; 4] = *b"BRM1";
pub const MEDIA_HEADER_LENGTH: usize = 32;
pub const MEDIA_PROTOCOL_MAJOR: u16 = 2;
pub const MEDIA_PROTOCOL_MINOR: u16 = 10;

#[cfg(test)]
mod tests;
