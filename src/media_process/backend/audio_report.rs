//! The decode report of a source that has no video.

use super::elapsed_micros;
use crate::media_protocol::{MediaBufferedExtent, MediaCodecFamily, MediaDecodeReport};
use std::time::Instant;

pub(super) struct AudioTotals {
    pub(super) codec: MediaCodecFamily,
    pub(super) sample_rate: u32,
    pub(super) channels: u16,
    pub(super) samples: u32,
    pub(super) bytes: u64,
    pub(super) first_timestamp_100ns: i64,
    pub(super) last_timestamp_100ns: i64,
    pub(super) end_100ns: u64,
}

impl AudioTotals {
    pub(super) fn report(self, encoded_bytes: u64, started: Instant) -> MediaDecodeReport {
        MediaDecodeReport {
            buffered: MediaBufferedExtent {
                audio_start_100ns: self.first_timestamp_100ns,
                audio_end_100ns: self.end_100ns,
                ..MediaBufferedExtent::default()
            },
            encoded_bytes,
            video_codec: MediaCodecFamily::None,
            audio_codec: self.codec,
            source_reader_hresult: 0,
            video_decode_hresult: 0,
            audio_decode_hresult: 0,
            video_width: 0,
            video_height: 0,
            audio_sample_rate: self.sample_rate,
            audio_channels: self.channels,
            video_samples: 0,
            audio_samples: self.samples,
            video_decoded_bytes: 0,
            audio_decoded_bytes: self.bytes,
            video_first_timestamp_100ns: 0,
            video_last_timestamp_100ns: 0,
            audio_first_timestamp_100ns: self.first_timestamp_100ns,
            audio_last_timestamp_100ns: self.last_timestamp_100ns,
            duration_100ns: self.end_100ns,
            decode_micros: elapsed_micros(started),
        }
    }
}
