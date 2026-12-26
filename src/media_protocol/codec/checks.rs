//! Payload rules that both the encoder and the decoder enforce.

use super::MediaProtocolError;
use crate::media_protocol::{
    MediaBufferedExtent, MediaCodecFamily, MediaDecodeReport, MediaLimits, MediaVideoFrameMetadata,
};

pub(super) fn encoded_length(length: u64) -> Result<(), MediaProtocolError> {
    if length > MediaLimits::default().max_encoded_queue_bytes {
        return Err(MediaProtocolError::InvalidPayload("encoded length"));
    }
    Ok(())
}

/// Separate tracks are sent as two consecutive sources that share one queue budget.
pub(super) fn adaptive_sources(
    [video_source_id, audio_source_id]: [u64; 2],
    [video_length, audio_length]: [u64; 2],
    field: &'static str,
) -> Result<(), MediaProtocolError> {
    let encoded_length = video_length
        .checked_add(audio_length)
        .ok_or(MediaProtocolError::InvalidPayload("encoded length"))?;
    if audio_source_id != video_source_id.checked_add(1).unwrap_or_default()
        || encoded_length == 0
        || encoded_length > MediaLimits::default().max_encoded_queue_bytes
    {
        return Err(MediaProtocolError::InvalidPayload(field));
    }
    Ok(())
}

pub(super) fn volume(volume_millis: u16) -> Result<(), MediaProtocolError> {
    if volume_millis > 1_000 {
        return Err(MediaProtocolError::InvalidPayload("playback volume"));
    }
    Ok(())
}

pub(super) fn seek_position(position_100ns: u64) -> Result<(), MediaProtocolError> {
    if position_100ns > crate::limits::MAX_MEDIA_DURATION_100NS {
        return Err(MediaProtocolError::InvalidPayload("playback seek position"));
    }
    Ok(())
}

pub(super) fn append_report(
    encoded_bytes: u64,
    duration_100ns: u64,
    buffered: MediaBufferedExtent,
) -> Result<(), MediaProtocolError> {
    if encoded_bytes > MediaLimits::default().max_encoded_bytes
        || duration_100ns > crate::limits::MAX_MEDIA_DURATION_100NS
        || buffered.end_100ns() > duration_100ns
    {
        return Err(MediaProtocolError::InvalidPayload("adaptive append report"));
    }
    Ok(())
}

pub(super) fn decoded(
    report: MediaDecodeReport,
    frame: Option<MediaVideoFrameMetadata>,
) -> Result<(), MediaProtocolError> {
    report.validate(MediaLimits::default())?;
    if frame.is_some() != (report.video_codec == MediaCodecFamily::H264) {
        return Err(MediaProtocolError::InvalidPayload(
            "decoded video frame presence",
        ));
    }
    frame.map_or(Ok(()), video_frame)
}

pub(super) fn video_frame(frame: MediaVideoFrameMetadata) -> Result<(), MediaProtocolError> {
    frame
        .validate()
        .map_err(|_| MediaProtocolError::InvalidPayload("video frame metadata"))
}
