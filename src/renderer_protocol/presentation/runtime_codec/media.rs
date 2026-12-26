//! Playback state of the document's media.

use super::*;
use crate::renderer_protocol::MediaRuntimeReport;

pub(super) fn encode(
    writer: &mut WireWriter,
    report: Option<&MediaRuntimeReport>,
) -> Result<(), ProtocolError> {
    writer.bool(report.is_some());
    let Some(report) = report else {
        return Ok(());
    };
    writer.bool(report.active);
    writer.bool(report.playing);
    writer.bool(report.ended);
    writer.u64(report.current_time_100ns);
    writer.u64(report.duration_100ns);
    for value in [
        &report.backend,
        &report.mime_type,
        &report.video_codec,
        &report.audio_codec,
    ] {
        if value.len() > MAX_RUNTIME_REPORT_TEXT_BYTES {
            return Err(ProtocolError::InvalidPayload("media runtime text"));
        }
        writer.string(value)?;
    }
    writer.u64(report.encoded_queue_bytes);
    writer.u64(report.encoded_queue_limit_bytes);
    writer.u16(report.decoded_frame_queue_depth);
    writer.u16(report.decoded_frame_queue_limit);
    writer.u64(report.frames_submitted);
    writer.u64(report.dropped_frames);
    writer.u32(report.width);
    writer.u32(report.height);
    writer.bool(report.failure.is_some());
    if let Some(failure) = &report.failure {
        if failure.len() > MAX_RUNTIME_REPORT_TEXT_BYTES {
            return Err(ProtocolError::InvalidPayload("media runtime failure"));
        }
        writer.string(failure)?;
    }
    Ok(())
}

pub(super) fn decode(reader: &mut WireReader<'_>) -> Result<MediaRuntimeReport, ProtocolError> {
    let [active, playing, ended] = reader.array(WireReader::bool)?;
    let [current_time_100ns, duration_100ns] = reader.array(WireReader::u64)?;
    let [backend, mime_type, video_codec, audio_codec] =
        reader.array(|reader| reader.string(MAX_RUNTIME_REPORT_TEXT_BYTES))?;
    let [encoded_queue_bytes, encoded_queue_limit_bytes] = reader.array(WireReader::u64)?;
    let [decoded_frame_queue_depth, decoded_frame_queue_limit] = reader.array(WireReader::u16)?;
    let [frames_submitted, dropped_frames] = reader.array(WireReader::u64)?;
    let [width, height] = reader.array(WireReader::u32)?;
    Ok(MediaRuntimeReport {
        active,
        playing,
        ended,
        current_time_100ns,
        duration_100ns,
        backend,
        mime_type,
        video_codec,
        audio_codec,
        encoded_queue_bytes,
        encoded_queue_limit_bytes,
        decoded_frame_queue_depth,
        decoded_frame_queue_limit,
        frames_submitted,
        dropped_frames,
        width,
        height,
        failure: reader.optional(|reader| reader.string(MAX_RUNTIME_REPORT_TEXT_BYTES))?,
    })
}
