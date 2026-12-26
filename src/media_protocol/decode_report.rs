use super::{MediaCodecFamily, MediaLimits, MediaProtocolError};
use crate::limits::{
    MAX_MEDIA_DECODED_AUDIO_SAMPLE_BYTES, MAX_MEDIA_DECODED_SAMPLES, MAX_MEDIA_DURATION_100NS,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaDecodeReport {
    pub buffered: super::MediaBufferedExtent,
    pub encoded_bytes: u64,
    pub video_codec: MediaCodecFamily,
    pub audio_codec: MediaCodecFamily,
    pub source_reader_hresult: i32,
    pub video_decode_hresult: i32,
    pub audio_decode_hresult: i32,
    pub video_width: u32,
    pub video_height: u32,
    pub audio_sample_rate: u32,
    pub audio_channels: u16,
    pub video_samples: u32,
    pub audio_samples: u32,
    pub video_decoded_bytes: u64,
    pub audio_decoded_bytes: u64,
    pub video_first_timestamp_100ns: i64,
    pub video_last_timestamp_100ns: i64,
    pub audio_first_timestamp_100ns: i64,
    pub audio_last_timestamp_100ns: i64,
    pub duration_100ns: u64,
    pub decode_micros: u64,
}

impl MediaDecodeReport {
    pub fn validate(self, limits: MediaLimits) -> Result<(), MediaProtocolError> {
        limits.validate()?;
        self.buffered.validate()?;
        let checks = [
            (
                self.has_valid_source_length(limits),
                "decoded source length",
            ),
            (self.has_admitted_codecs(), "decoded codec family"),
            (self.has_matching_extents(), "decoded buffered extents"),
            (self.has_decode_success(), "decode HRESULT"),
            (self.has_valid_video(limits), "decoded video dimensions"),
            (self.has_valid_audio_format(), "decoded audio format"),
            (self.has_valid_opus_format(), "decoded Opus format"),
            (self.has_valid_sample_counts(), "decoded sample count"),
        ];
        for (valid, field) in checks {
            if !valid {
                return Err(MediaProtocolError::InvalidPayload(field));
            }
        }
        self.validate_decoded_bytes(limits)?;
        if self.duration_100ns == 0 || self.duration_100ns > MAX_MEDIA_DURATION_100NS {
            return Err(MediaProtocolError::InvalidPayload("decoded duration"));
        }
        if !self.has_valid_timestamps() {
            return Err(MediaProtocolError::InvalidPayload(
                "decoded timestamp bounds",
            ));
        }
        // decode_micros is diagnostic wall-clock time, not a resource bound. A
        // preempted worker can report more than the command deadline even after
        // a valid decode; the browser enforces that deadline while receiving the
        // response, independently of this untrusted telemetry field.
        Ok(())
    }

    fn has_video(&self) -> bool {
        self.video_codec == MediaCodecFamily::H264
    }

    fn has_audio(&self) -> bool {
        self.audio_codec != MediaCodecFamily::None
    }

    fn has_valid_source_length(&self, limits: MediaLimits) -> bool {
        self.encoded_bytes != 0 && self.encoded_bytes <= limits.max_encoded_bytes
    }

    /// Video is H.264 with AAC-LC or no audio. Audio alone may use any known audio codec.
    fn has_admitted_codecs(&self) -> bool {
        match self.video_codec {
            MediaCodecFamily::H264 => matches!(
                self.audio_codec,
                MediaCodecFamily::None | MediaCodecFamily::AacLc
            ),
            MediaCodecFamily::None => matches!(
                self.audio_codec,
                MediaCodecFamily::AacLc
                    | MediaCodecFamily::Aac
                    | MediaCodecFamily::Pcm
                    | MediaCodecFamily::Mp3
                    | MediaCodecFamily::Flac
                    | MediaCodecFamily::Vorbis
                    | MediaCodecFamily::Opus
            ),
            _ => false,
        }
    }

    fn has_matching_extents(&self) -> bool {
        self.buffered.end_100ns() <= self.duration_100ns
            && (self.buffered.video_end_100ns != 0) == self.has_video()
            && (self.buffered.audio_end_100ns != 0) == self.has_audio()
    }

    fn has_decode_success(&self) -> bool {
        self.source_reader_hresult >= 0
            && self.video_decode_hresult >= 0
            && self.audio_decode_hresult >= 0
    }

    fn has_valid_video(&self, limits: MediaLimits) -> bool {
        if self.has_video() {
            let dimensions = 1..=limits.max_dimension;
            return dimensions.contains(&self.video_width)
                && dimensions.contains(&self.video_height)
                && self.buffered.video_end_100ns != 0;
        }
        self.video_width == 0
            && self.video_height == 0
            && self.buffered.video_end_100ns == 0
            && self.video_samples == 0
            && self.video_decoded_bytes == 0
            && self.video_first_timestamp_100ns == 0
            && self.video_last_timestamp_100ns == 0
    }

    fn has_valid_audio_format(&self) -> bool {
        if self.has_audio() {
            return (1..=384_000).contains(&self.audio_sample_rate)
                && (1..=32).contains(&self.audio_channels);
        }
        self.audio_sample_rate == 0 && self.audio_channels == 0
    }

    /// The admitted family-0 Ogg/Opus path presents fixed 48 kHz mono/stereo
    /// PCM. Do not accept codec telemetry advertising unimplemented layouts.
    fn has_valid_opus_format(&self) -> bool {
        self.audio_codec != MediaCodecFamily::Opus
            || (self.audio_sample_rate == 48_000 && matches!(self.audio_channels, 1 | 2))
    }

    fn has_valid_sample_counts(&self) -> bool {
        let audio_is_consistent = if self.has_audio() {
            self.audio_samples != 0
        } else {
            self.audio_samples == 0
                && self.audio_first_timestamp_100ns == 0
                && self.audio_last_timestamp_100ns == 0
        };
        audio_is_consistent
            && (!self.has_video() || self.video_samples != 0)
            && self.video_samples as usize <= MAX_MEDIA_DECODED_SAMPLES
            && self.audio_samples as usize <= MAX_MEDIA_DECODED_SAMPLES
    }

    fn validate_decoded_bytes(&self, limits: MediaLimits) -> Result<(), MediaProtocolError> {
        // These counters describe cumulative streamed output, not resident allocations. Video is
        // pull-decoded one frame at a time and audio samples are consumed by the bounded output
        // queue. Bound each unit and the independently checked sample counts instead of rejecting
        // ordinary high-frame-rate segments because their theoretical full decode exceeds RAM.
        let maximum_video_bytes = limits
            .max_decoded_frame_bytes
            .checked_mul(u64::from(self.video_samples))
            .ok_or(MediaProtocolError::InvalidPayload(
                "decoded video byte count",
            ))?;
        let maximum_audio_bytes = (MAX_MEDIA_DECODED_AUDIO_SAMPLE_BYTES as u64)
            .checked_mul(u64::from(self.audio_samples))
            .ok_or(MediaProtocolError::InvalidPayload(
                "decoded audio byte count",
            ))?;
        if self.has_video()
            && (self.video_decoded_bytes == 0 || self.video_decoded_bytes > maximum_video_bytes)
        {
            return Err(MediaProtocolError::InvalidPayload("decoded byte count"));
        }
        if (self.has_audio() && self.audio_decoded_bytes == 0)
            || self.audio_decoded_bytes > maximum_audio_bytes
        {
            return Err(MediaProtocolError::InvalidPayload("decoded byte count"));
        }
        Ok(())
    }

    fn has_valid_timestamps(&self) -> bool {
        [
            (
                self.video_first_timestamp_100ns,
                self.video_last_timestamp_100ns,
            ),
            (
                self.audio_first_timestamp_100ns,
                self.audio_last_timestamp_100ns,
            ),
        ]
        .iter()
        .all(|(first, last)| {
            first <= last
                && first.unsigned_abs() <= MAX_MEDIA_DURATION_100NS
                && last.unsigned_abs() <= MAX_MEDIA_DURATION_100NS
        })
    }
}
