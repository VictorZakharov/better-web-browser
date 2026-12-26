use super::super::wire::{
    boolean, encode_buffered, encode_frame_metadata, vec_i32, vec_i64, vec_nonzero_u64s, vec_u16,
    vec_u32, vec_u64,
};
use super::super::{
    MediaProtocolError, WORKER_APPENDED, WORKER_CAPABILITY, WORKER_DECODE_FAILED, WORKER_DECODED,
    WORKER_END_OF_STREAM, WORKER_FRAME_ACKNOWLEDGED, WORKER_FRAME_READY, WORKER_GRAPH_PCM_STATUS,
    WORKER_LIVE_VIDEO_CHUNK, WORKER_PLAYBACK_STATE, WORKER_PONG, WORKER_READY, WORKER_RESTRICTIONS,
    WORKER_SHUTDOWN_COMPLETE, checks, live_video,
};
use super::{frame, identifiers};
use crate::media_frame_protocol::MediaVideoFrameMetadata;
use crate::media_protocol::{
    GraphPcmHealth, GraphPcmStatus, MediaBufferedExtent, MediaCapabilityReport, MediaDecodeReport,
    MediaLimits, MediaPlaybackState, MediaRestrictionReport, WorkerMediaMessage,
};

pub(in crate::media_protocol::codec) fn worker(
    message: WorkerMediaMessage,
) -> Result<(u16, Vec<u8>), MediaProtocolError> {
    let mut payload = Vec::new();
    let output = &mut payload;
    let kind = match message {
        WorkerMediaMessage::Ready { nonce, containment } => {
            output.extend_from_slice(nonce.as_bytes());
            boolean(output, containment.app_container);
            boolean(output, containment.no_console_window);
            boolean(output, containment.minimal_environment);
            Ok(WORKER_READY)
        }
        WorkerMediaMessage::Pong(token) => {
            vec_u64(output, token);
            Ok(WORKER_PONG)
        }
        WorkerMediaMessage::ShutdownComplete => Ok(WORKER_SHUTDOWN_COMPLETE),
        WorkerMediaMessage::Capability { request_id, report } => {
            capability(output, request_id, report)
        }
        WorkerMediaMessage::Decoded {
            request_id,
            report,
            frame,
        } => decoded(output, request_id, report, frame),
        WorkerMediaMessage::Appended {
            buffered,
            request_id,
            source_id,
            encoded_bytes,
            duration_100ns,
        } => appended(
            output,
            [request_id, source_id],
            encoded_bytes,
            duration_100ns,
            buffered,
        ),
        WorkerMediaMessage::DecodeFailed { request_id, error } => {
            decode_failed(output, request_id, &error)
        }
        WorkerMediaMessage::FrameAcknowledged {
            source_id,
            frame_id,
        } => frame(output, WORKER_FRAME_ACKNOWLEDGED, source_id, frame_id),
        WorkerMediaMessage::FrameReady { frame } => checks::video_frame(frame).map(|()| {
            encode_frame_metadata(output, frame);
            WORKER_FRAME_READY
        }),
        WorkerMediaMessage::EndOfStream { source_id } => {
            identifiers(output, WORKER_END_OF_STREAM, [(source_id, "frame source")])
        }
        WorkerMediaMessage::PlaybackState(state) => playback_state(output, state),
        WorkerMediaMessage::GraphPcmStatus {
            request_id,
            status,
            health,
        } => graph_pcm_status(output, request_id, status, health),
        WorkerMediaMessage::LiveVideoChunk(chunk) => {
            live_video::encode_chunk(output, chunk).map(|()| WORKER_LIVE_VIDEO_CHUNK)
        }
        WorkerMediaMessage::Restrictions(report) => {
            restrictions(output, report);
            Ok(WORKER_RESTRICTIONS)
        }
    }?;
    Ok((kind, payload))
}

fn capability(
    payload: &mut Vec<u8>,
    request_id: u64,
    report: MediaCapabilityReport,
) -> Result<u16, MediaProtocolError> {
    vec_nonzero_u64s(payload, [(request_id, "capability request")])?;
    report.validate(MediaLimits::default())?;
    vec_i32(payload, report.startup_hresult);
    vec_i32(payload, report.h264_hresult);
    vec_i32(payload, report.aac_hresult);
    vec_i32(payload, report.flac_hresult);
    vec_u16(payload, report.h264_decoders);
    vec_u16(payload, report.aac_decoders);
    vec_u16(payload, report.flac_decoders);
    vec_u64(payload, report.probe_micros);
    Ok(WORKER_CAPABILITY)
}

fn decoded(
    payload: &mut Vec<u8>,
    request_id: u64,
    report: MediaDecodeReport,
    frame: Option<MediaVideoFrameMetadata>,
) -> Result<u16, MediaProtocolError> {
    vec_nonzero_u64s(payload, [(request_id, "decode request")])?;
    checks::decoded(report, frame)?;
    vec_u64(payload, report.encoded_bytes);
    vec_u16(payload, report.video_codec.wire_code());
    vec_u16(payload, report.audio_codec.wire_code());
    vec_i32(payload, report.source_reader_hresult);
    vec_i32(payload, report.video_decode_hresult);
    vec_i32(payload, report.audio_decode_hresult);
    vec_u32(payload, report.video_width);
    vec_u32(payload, report.video_height);
    vec_u32(payload, report.audio_sample_rate);
    vec_u16(payload, report.audio_channels);
    vec_u32(payload, report.video_samples);
    vec_u32(payload, report.audio_samples);
    vec_u64(payload, report.video_decoded_bytes);
    vec_u64(payload, report.audio_decoded_bytes);
    vec_i64(payload, report.video_first_timestamp_100ns);
    vec_i64(payload, report.video_last_timestamp_100ns);
    vec_i64(payload, report.audio_first_timestamp_100ns);
    vec_i64(payload, report.audio_last_timestamp_100ns);
    vec_u64(payload, report.duration_100ns);
    vec_u64(payload, report.decode_micros);
    encode_buffered(payload, report.buffered);
    boolean(payload, frame.is_some());
    if let Some(frame) = frame {
        encode_frame_metadata(payload, frame);
    }
    Ok(WORKER_DECODED)
}

fn appended(
    payload: &mut Vec<u8>,
    [request_id, source_id]: [u64; 2],
    encoded_bytes: u64,
    duration_100ns: u64,
    buffered: MediaBufferedExtent,
) -> Result<u16, MediaProtocolError> {
    vec_nonzero_u64s(
        payload,
        [
            (request_id, "append request"),
            (source_id, "playback source"),
            (encoded_bytes, "encoded length"),
            (duration_100ns, "media duration"),
        ],
    )?;
    buffered.validate()?;
    checks::append_report(encoded_bytes, duration_100ns, buffered)?;
    encode_buffered(payload, buffered);
    Ok(WORKER_APPENDED)
}

fn decode_failed(
    payload: &mut Vec<u8>,
    request_id: u64,
    error: &str,
) -> Result<u16, MediaProtocolError> {
    vec_nonzero_u64s(payload, [(request_id, "decode request")])?;
    if error.is_empty() || error.len() > crate::limits::MAX_MEDIA_FAILURE_BYTES {
        return Err(MediaProtocolError::InvalidPayload("media failure text"));
    }
    vec_u16(payload, error.len() as u16);
    payload.extend_from_slice(error.as_bytes());
    Ok(WORKER_DECODE_FAILED)
}

fn playback_state(
    payload: &mut Vec<u8>,
    state: MediaPlaybackState,
) -> Result<u16, MediaProtocolError> {
    state.validate()?;
    vec_u64(payload, state.source_id);
    vec_u64(payload, state.position_100ns);
    vec_u64(payload, state.duration_100ns);
    boolean(payload, state.playing);
    boolean(payload, state.ended);
    Ok(WORKER_PLAYBACK_STATE)
}

fn graph_pcm_status(
    payload: &mut Vec<u8>,
    request_id: u64,
    status: GraphPcmStatus,
    health: GraphPcmHealth,
) -> Result<u16, MediaProtocolError> {
    vec_nonzero_u64s(payload, [(request_id, "graph PCM request")])?;
    health.validate()?;
    payload.push(status as u8);
    vec_u64(payload, health.submitted_frames);
    vec_u64(payload, health.played_frames);
    vec_u64(payload, health.underruns);
    boolean(payload, health.playing);
    Ok(WORKER_GRAPH_PCM_STATUS)
}

fn restrictions(payload: &mut Vec<u8>, report: MediaRestrictionReport) {
    boolean(payload, report.child_launch_denied);
    boolean(payload, report.loopback_denied);
    boolean(payload, report.internet_denied);
    vec_i32(payload, report.child_error);
    vec_i32(payload, report.loopback_error);
    vec_i32(payload, report.internet_error);
}
