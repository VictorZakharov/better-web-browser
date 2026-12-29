use super::compressed_audio::{self, CompressedDecoder};
use super::flac::FlacDecoder;
use super::ogg_vorbis::VorbisDecoder;
use super::opus::OpusDecoder;
use super::{
    ComApartment, MediaFoundation, output_type, seek_source_reader, select_stream, source_reader,
    stream::copy_sample, verify_native_type,
};
use crate::limits::{
    MAX_MEDIA_DECODED_AUDIO_SAMPLE_BYTES, MAX_MEDIA_DECODED_SAMPLES, MAX_MEDIA_DURATION_100NS,
};
use crate::media_protocol::MediaCodecFamily;
use windows::Win32::Media::MediaFoundation::{
    IMFSourceReader, MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_NUM_CHANNELS,
    MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_SOURCE_READER_FIRST_AUDIO_STREAM,
    MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR, MFAudioFormat_AAC, MFAudioFormat_FLAC,
    MFAudioFormat_MP3, MFAudioFormat_PCM, MFMediaType_Audio,
};

const PCM_BITS_PER_SAMPLE: u32 = 16;
const TIMESTAMP_ROUNDING_100NS: i64 = 10_000;

/// Pull-driven allowlisted audio-to-PCM decoder owned by the restricted media process.
pub(in crate::media_process) enum AudioDecoder {
    Native(MfAudioDecoder),
    Compressed(Box<CompressedDecoder>),
    Flac(Box<FlacDecoder>),
    Vorbis(Box<VorbisDecoder>),
    Opus(Box<OpusDecoder>),
}

impl AudioDecoder {
    pub(in crate::media_process) fn open(
        bytes: &[u8],
        codec: MediaCodecFamily,
        expected_samples: u32,
        expected_sample_rate: u32,
        expected_channels: u16,
    ) -> Result<Self, String> {
        if crate::opus_audio::sniff(bytes) {
            if codec != MediaCodecFamily::Opus {
                return Err("Opus codec disagreed with the decode report".into());
            }
            return OpusDecoder::open(
                bytes,
                expected_samples,
                expected_sample_rate,
                expected_channels,
            )
            .map(|decoder| Self::Opus(Box::new(decoder)));
        }
        if let Some(kind) = compressed_audio::classify(bytes) {
            if compressed_audio::codec(kind) != codec {
                return Err("compressed audio codec disagreed with the decode report".into());
            }
            return CompressedDecoder::open(
                bytes,
                kind,
                expected_samples,
                expected_sample_rate,
                expected_channels,
            )
            .map(|decoder| Self::Compressed(Box::new(decoder)));
        }
        if codec == MediaCodecFamily::Flac && super::flac::is_flac(bytes) {
            return FlacDecoder::open(
                bytes,
                expected_samples,
                expected_sample_rate,
                expected_channels,
            )
            .map(|decoder| Self::Flac(Box::new(decoder)));
        }
        if codec == MediaCodecFamily::Vorbis {
            return VorbisDecoder::open(
                bytes,
                expected_samples,
                expected_sample_rate,
                expected_channels,
            )
            .map(|decoder| Self::Vorbis(Box::new(decoder)));
        }
        MfAudioDecoder::open(
            bytes,
            codec,
            expected_samples,
            expected_sample_rate,
            expected_channels,
        )
        .map(Self::Native)
    }

    pub(in crate::media_process) fn seek(&mut self, position_100ns: u64) -> Result<(), String> {
        match self {
            Self::Native(decoder) => decoder.seek(position_100ns),
            Self::Compressed(decoder) => decoder.seek(position_100ns),
            Self::Flac(decoder) => decoder.seek(position_100ns),
            Self::Vorbis(decoder) => decoder.seek(position_100ns),
            Self::Opus(decoder) => decoder.seek(position_100ns),
        }
    }

    /// Decodes earlier samples without returning them. Only fragmented MP4 is appended in parts, and
    /// that always uses the native decoder.
    pub(in crate::media_process) fn discard_before(&mut self, position_100ns: u64) {
        if let Self::Native(decoder) = self {
            decoder.first_timestamp = position_100ns as i64 - TIMESTAMP_ROUNDING_100NS;
        }
    }

    pub(in crate::media_process) fn next_sample(&mut self) -> Result<Option<Vec<u8>>, String> {
        match self {
            Self::Native(decoder) => decoder.next_sample(),
            Self::Compressed(decoder) => decoder.next_sample(),
            Self::Flac(decoder) => decoder.next_sample(),
            Self::Vorbis(decoder) => decoder.next_sample(),
            Self::Opus(decoder) => decoder.next_sample(),
        }
    }
}

pub(in crate::media_process) struct MfAudioDecoder {
    reader: IMFSourceReader,
    remaining_samples: u32,
    total_samples: u32,
    maximum_sample_bytes: u64,
    last_timestamp: Option<i64>,
    first_timestamp: i64,
    _foundation: MediaFoundation,
    _apartment: ComApartment,
}

/// Opens the audio stream of a source and checks that its container agrees with `codec`.
fn native_reader(bytes: &[u8], codec: MediaCodecFamily) -> Result<IMFSourceReader, String> {
    let reader = source_reader(bytes)?;
    select_stream(
        &reader,
        MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32,
        "playback audio",
    )?;
    let native_subtype = match codec {
        MediaCodecFamily::AacLc | MediaCodecFamily::Aac => MFAudioFormat_AAC,
        MediaCodecFamily::Mp3 => MFAudioFormat_MP3,
        MediaCodecFamily::Flac => MFAudioFormat_FLAC,
        MediaCodecFamily::Pcm => MFAudioFormat_PCM,
        _ => return Err("playback audio codec is unsupported".into()),
    };
    verify_native_type(
        &reader,
        MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32,
        MFMediaType_Audio,
        native_subtype,
        "playback audio",
    )?;
    Ok(reader)
}

/// Selects PCM output and returns its sample rate, channel count and sample size.
fn configure_pcm(reader: &IMFSourceReader) -> Result<(u32, u32, u32), String> {
    let audio_type = output_type(MFMediaType_Audio, MFAudioFormat_PCM)?;
    unsafe {
        reader
            .SetCurrentMediaType(
                MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32,
                None,
                &audio_type,
            )
            .map_err(|error| format!("configure playback PCM output: {error}"))?;
    }
    let current = unsafe {
        reader
            .GetCurrentMediaType(MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32)
            .map_err(|error| format!("read playback audio format: {error}"))?
    };
    let sample_rate = unsafe {
        current
            .GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)
            .map_err(|error| format!("read playback audio sample rate: {error}"))?
    };
    let channels = unsafe {
        current
            .GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)
            .map_err(|error| format!("read playback audio channels: {error}"))?
    };
    let bits = unsafe {
        current
            .GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE)
            .unwrap_or(PCM_BITS_PER_SAMPLE)
    };
    Ok((sample_rate, channels, bits))
}

impl MfAudioDecoder {
    fn open(
        bytes: &[u8],
        codec: MediaCodecFamily,
        expected_samples: u32,
        expected_sample_rate: u32,
        expected_channels: u16,
    ) -> Result<Self, String> {
        if expected_samples == 0 || expected_samples as usize > MAX_MEDIA_DECODED_SAMPLES {
            return Err("decoded audio sample count exceeds worker limit".into());
        }
        let apartment = ComApartment::initialize()
            .map_err(|status| format!("initialize audio COM apartment: HRESULT {status:#x}"))?;
        let foundation = MediaFoundation::start()
            .map_err(|status| format!("start audio Media Foundation: HRESULT {status:#x}"))?;
        let reader = native_reader(bytes, codec)?;
        let (sample_rate, channels, bits) = configure_pcm(&reader)?;
        if sample_rate != expected_sample_rate
            || channels != u32::from(expected_channels)
            || bits != PCM_BITS_PER_SAMPLE
        {
            return Err("playback PCM format disagreed with the decode report".into());
        }
        Ok(Self {
            reader,
            remaining_samples: expected_samples,
            total_samples: expected_samples,
            maximum_sample_bytes: MAX_MEDIA_DECODED_AUDIO_SAMPLE_BYTES as u64,
            last_timestamp: None,
            first_timestamp: i64::MIN,
            _foundation: foundation,
            _apartment: apartment,
        })
    }

    fn seek(&mut self, position_100ns: u64) -> Result<(), String> {
        seek_source_reader(&self.reader, position_100ns)?;
        self.remaining_samples = self.total_samples;
        self.last_timestamp = None;
        Ok(())
    }

    fn next_sample(&mut self) -> Result<Option<Vec<u8>>, String> {
        if self.remaining_samples == 0 {
            return Ok(None);
        }
        loop {
            let mut flags = 0_u32;
            let mut timestamp = 0_i64;
            let mut sample = None;
            unsafe {
                self.reader
                    .ReadSample(
                        MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut timestamp),
                        Some(&mut sample),
                    )
                    .map_err(|error| format!("decode playback audio sample: {error}"))?;
            }
            if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                return Err("Media Foundation reported a playback audio error".into());
            }
            if let Some(sample) = sample {
                if timestamp.unsigned_abs() > MAX_MEDIA_DURATION_100NS
                    || self.last_timestamp.is_some_and(|last| timestamp < last)
                {
                    return Err("playback audio timestamp is invalid".into());
                }
                self.last_timestamp = Some(timestamp);
                self.remaining_samples -= 1;
                if timestamp < self.first_timestamp {
                    continue;
                }
                return copy_sample(&sample, "playback audio", self.maximum_sample_bytes).map(Some);
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                self.remaining_samples = 0;
                return Ok(None);
            }
        }
    }
}
