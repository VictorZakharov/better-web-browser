use super::super::wire::{Cursor, decode_buffered, decode_frame_metadata};
use super::super::{
    MediaProtocolError, WORKER_APPENDED, WORKER_CAPABILITY, WORKER_DECODE_FAILED, WORKER_DECODED,
    WORKER_END_OF_STREAM, WORKER_FRAME_ACKNOWLEDGED, WORKER_FRAME_READY, WORKER_GRAPH_PCM_STATUS,
    WORKER_LIVE_VIDEO_CHUNK, WORKER_PLAYBACK_STATE, WORKER_PONG, WORKER_READY, WORKER_RESTRICTIONS,
    WORKER_SHUTDOWN_COMPLETE, checks, live_video,
};
use crate::media_protocol::{
    ContainmentReport, GraphPcmHealth, GraphPcmStatus, MediaCapabilityReport, MediaCodecFamily,
    MediaDecodeReport, MediaLimits, MediaPlaybackState, MediaRestrictionReport, Nonce,
    WorkerMediaMessage,
};

pub(in crate::media_protocol::codec) fn worker(
    kind: u16,
    payload: &[u8],
) -> Result<WorkerMediaMessage, MediaProtocolError> {
    let mut cursor = Cursor::new(payload);
    let message = match kind {
        WORKER_DECODED | WORKER_APPENDED | WORKER_DECODE_FAILED | WORKER_CAPABILITY => {
            decode_result(kind, &mut cursor)
        }
        WORKER_FRAME_ACKNOWLEDGED
        | WORKER_FRAME_READY
        | WORKER_END_OF_STREAM
        | WORKER_PLAYBACK_STATE
        | WORKER_GRAPH_PCM_STATUS
        | WORKER_LIVE_VIDEO_CHUNK => playback_event(kind, &mut cursor),
        _ => process_event(kind, &mut cursor),
    }?;
    cursor.finish()?;
    validate(&message)?;
    Ok(message)
}

/// Checks made only once the whole payload has the expected length.
fn validate(message: &WorkerMediaMessage) -> Result<(), MediaProtocolError> {
    match message {
        WorkerMediaMessage::Capability { report, .. } => report.validate(MediaLimits::default()),
        WorkerMediaMessage::Decoded { report, frame, .. } => checks::decoded(*report, *frame),
        WorkerMediaMessage::FrameReady { frame } => checks::video_frame(*frame),
        WorkerMediaMessage::PlaybackState(state) => state.validate(),
        _ => Ok(()),
    }
}

fn process_event(
    kind: u16,
    cursor: &mut Cursor<'_>,
) -> Result<WorkerMediaMessage, MediaProtocolError> {
    Ok(match kind {
        WORKER_READY => {
            let nonce = Nonce::new(cursor.array()?);
            let [app_container, no_console_window, minimal_environment] =
                cursor.each(Cursor::boolean)?;
            WorkerMediaMessage::Ready {
                nonce,
                containment: ContainmentReport {
                    app_container,
                    no_console_window,
                    minimal_environment,
                },
            }
        }
        WORKER_PONG => WorkerMediaMessage::Pong(cursor.u64()?),
        WORKER_SHUTDOWN_COMPLETE => WorkerMediaMessage::ShutdownComplete,
        WORKER_RESTRICTIONS => WorkerMediaMessage::Restrictions(restrictions(cursor)?),
        _ => return Err(MediaProtocolError::UnexpectedMessage(kind)),
    })
}

fn restrictions(cursor: &mut Cursor<'_>) -> Result<MediaRestrictionReport, MediaProtocolError> {
    let [child_launch_denied, loopback_denied, internet_denied] = cursor.each(Cursor::boolean)?;
    let [child_error, loopback_error, internet_error] = cursor.each(Cursor::i32)?;
    Ok(MediaRestrictionReport {
        child_launch_denied,
        loopback_denied,
        internet_denied,
        child_error,
        loopback_error,
        internet_error,
    })
}

fn decode_result(
    kind: u16,
    cursor: &mut Cursor<'_>,
) -> Result<WorkerMediaMessage, MediaProtocolError> {
    Ok(match kind {
        WORKER_CAPABILITY => WorkerMediaMessage::Capability {
            request_id: cursor.nonzero_u64("capability request")?,
            report: capability_report(cursor)?,
        },
        WORKER_DECODED => WorkerMediaMessage::Decoded {
            request_id: cursor.nonzero_u64("decode request")?,
            report: decode_report(cursor)?,
            frame: cursor
                .boolean()?
                .then(|| decode_frame_metadata(cursor))
                .transpose()?,
        },
        WORKER_APPENDED => return appended(cursor),
        WORKER_DECODE_FAILED => WorkerMediaMessage::DecodeFailed {
            request_id: cursor.nonzero_u64("decode request")?,
            error: cursor.failure_string()?,
        },
        _ => return Err(MediaProtocolError::UnexpectedMessage(kind)),
    })
}

fn capability_report(cursor: &mut Cursor<'_>) -> Result<MediaCapabilityReport, MediaProtocolError> {
    let [startup_hresult, h264_hresult, aac_hresult, flac_hresult] = cursor.each(Cursor::i32)?;
    let [h264_decoders, aac_decoders, flac_decoders] = cursor.each(Cursor::u16)?;
    Ok(MediaCapabilityReport {
        startup_hresult,
        h264_hresult,
        aac_hresult,
        flac_hresult,
        h264_decoders,
        aac_decoders,
        flac_decoders,
        probe_micros: cursor.u64()?,
    })
}

fn decode_report(cursor: &mut Cursor<'_>) -> Result<MediaDecodeReport, MediaProtocolError> {
    let encoded_bytes = cursor.u64()?;
    let video_codec = codec_family(cursor)?;
    let audio_codec = codec_family(cursor)?;
    let [
        source_reader_hresult,
        video_decode_hresult,
        audio_decode_hresult,
    ] = cursor.each(Cursor::i32)?;
    let [video_width, video_height, audio_sample_rate] = cursor.each(Cursor::u32)?;
    let audio_channels = cursor.u16()?;
    let [video_samples, audio_samples] = cursor.each(Cursor::u32)?;
    let [video_decoded_bytes, audio_decoded_bytes] = cursor.each(Cursor::u64)?;
    let [
        video_first_timestamp_100ns,
        video_last_timestamp_100ns,
        audio_first_timestamp_100ns,
        audio_last_timestamp_100ns,
    ] = cursor.each(Cursor::i64)?;
    let [duration_100ns, decode_micros] = cursor.each(Cursor::u64)?;
    Ok(MediaDecodeReport {
        encoded_bytes,
        video_codec,
        audio_codec,
        source_reader_hresult,
        video_decode_hresult,
        audio_decode_hresult,
        video_width,
        video_height,
        audio_sample_rate,
        audio_channels,
        video_samples,
        audio_samples,
        video_decoded_bytes,
        audio_decoded_bytes,
        video_first_timestamp_100ns,
        video_last_timestamp_100ns,
        audio_first_timestamp_100ns,
        audio_last_timestamp_100ns,
        duration_100ns,
        decode_micros,
        buffered: decode_buffered(cursor)?,
    })
}

fn codec_family(cursor: &mut Cursor<'_>) -> Result<MediaCodecFamily, MediaProtocolError> {
    MediaCodecFamily::from_wire(cursor.u16()?)
}

fn appended(cursor: &mut Cursor<'_>) -> Result<WorkerMediaMessage, MediaProtocolError> {
    let [request_id, source_id, encoded_bytes, duration_100ns] = cursor.nonzero_u64s([
        "append request",
        "playback source",
        "encoded length",
        "media duration",
    ])?;
    let buffered = decode_buffered(cursor)?;
    checks::append_report(encoded_bytes, duration_100ns, buffered)?;
    Ok(WorkerMediaMessage::Appended {
        buffered,
        request_id,
        source_id,
        encoded_bytes,
        duration_100ns,
    })
}

fn playback_event(
    kind: u16,
    cursor: &mut Cursor<'_>,
) -> Result<WorkerMediaMessage, MediaProtocolError> {
    Ok(match kind {
        WORKER_FRAME_ACKNOWLEDGED => WorkerMediaMessage::FrameAcknowledged {
            source_id: cursor.nonzero_u64("frame source")?,
            frame_id: cursor.nonzero_u64("frame generation")?,
        },
        WORKER_FRAME_READY => WorkerMediaMessage::FrameReady {
            frame: decode_frame_metadata(cursor)?,
        },
        WORKER_END_OF_STREAM => WorkerMediaMessage::EndOfStream {
            source_id: cursor.nonzero_u64("frame source")?,
        },
        WORKER_PLAYBACK_STATE => return playback_state(cursor),
        WORKER_GRAPH_PCM_STATUS => return graph_pcm_status(cursor),
        WORKER_LIVE_VIDEO_CHUNK => {
            WorkerMediaMessage::LiveVideoChunk(live_video::decode_chunk(cursor)?)
        }
        _ => return Err(MediaProtocolError::UnexpectedMessage(kind)),
    })
}

fn playback_state(cursor: &mut Cursor<'_>) -> Result<WorkerMediaMessage, MediaProtocolError> {
    Ok(WorkerMediaMessage::PlaybackState(MediaPlaybackState {
        source_id: cursor.nonzero_u64("playback source")?,
        position_100ns: cursor.u64()?,
        duration_100ns: cursor.u64()?,
        playing: cursor.boolean()?,
        ended: cursor.boolean()?,
    }))
}

fn graph_pcm_status(cursor: &mut Cursor<'_>) -> Result<WorkerMediaMessage, MediaProtocolError> {
    Ok(WorkerMediaMessage::GraphPcmStatus {
        request_id: cursor.nonzero_u64("graph PCM request")?,
        status: GraphPcmStatus::from_wire(cursor.byte()?)?,
        health: GraphPcmHealth {
            submitted_frames: cursor.u64()?,
            played_frames: cursor.u64()?,
            underruns: cursor.u64()?,
            playing: cursor.boolean()?,
        }
        .validate()?,
    })
}
