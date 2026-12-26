use super::wire::{
    boolean, encode_frame_metadata, encode_limits, encode_test, require_nonzero, vec_i32, vec_i64,
    vec_u16, vec_u64,
};
use super::{
    BROWSER_ACKNOWLEDGE_FRAME, BROWSER_APPEND_TRACKS, BROWSER_CLOSE_GRAPH_PCM,
    BROWSER_DECODE_SOURCE, BROWSER_DECODE_TRACKS, BROWSER_HELLO, BROWSER_PING,
    BROWSER_PLAYBACK_STATE, BROWSER_PROBE, BROWSER_QUEUE_GRAPH_PCM, BROWSER_REQUEST_FRAME,
    BROWSER_SEEK_PLAYBACK, BROWSER_SET_PLAYBACK, BROWSER_SHUTDOWN, BROWSER_TEST,
    MediaProtocolError, WORKER_APPENDED, WORKER_CAPABILITY, WORKER_DECODE_FAILED, WORKER_DECODED,
    WORKER_END_OF_STREAM, WORKER_FRAME_ACKNOWLEDGED, WORKER_FRAME_READY, WORKER_GRAPH_PCM_STATUS,
    WORKER_PLAYBACK_STATE, WORKER_PONG, WORKER_READY, WORKER_RESTRICTIONS,
    WORKER_SHUTDOWN_COMPLETE,
};
use crate::media_protocol::{
    BrowserMediaMessage, MediaCodecFamily, MediaLimits, WorkerMediaMessage,
};

pub(super) fn browser(message: BrowserMediaMessage) -> Result<(u16, Vec<u8>), MediaProtocolError> {
    let mut payload = Vec::new();
    let kind = match message {
        BrowserMediaMessage::Hello { nonce, limits } => {
            limits.validate()?;
            payload.extend_from_slice(nonce.as_bytes());
            encode_limits(&mut payload, limits);
            BROWSER_HELLO
        }
        BrowserMediaMessage::Ping(token) => {
            vec_u64(&mut payload, token);
            BROWSER_PING
        }
        BrowserMediaMessage::Shutdown => BROWSER_SHUTDOWN,
        BrowserMediaMessage::Probe { request_id } => {
            require_nonzero(request_id, "probe request")?;
            vec_u64(&mut payload, request_id);
            BROWSER_PROBE
        }
        BrowserMediaMessage::DecodeSource {
            request_id,
            source_id,
            frame_id,
            encoded_length,
        } => {
            require_nonzero(request_id, "decode request")?;
            require_nonzero(source_id, "media source")?;
            require_nonzero(frame_id, "frame generation")?;
            require_nonzero(encoded_length, "encoded length")?;
            if encoded_length > MediaLimits::default().max_encoded_queue_bytes {
                return Err(MediaProtocolError::InvalidPayload("encoded length"));
            }
            vec_u64(&mut payload, request_id);
            vec_u64(&mut payload, source_id);
            vec_u64(&mut payload, frame_id);
            vec_u64(&mut payload, encoded_length);
            BROWSER_DECODE_SOURCE
        }
        BrowserMediaMessage::DecodeTracks {
            request_id,
            video_source_id,
            audio_source_id,
            frame_id,
            video_length,
            audio_length,
        } => {
            require_nonzero(request_id, "decode request")?;
            require_nonzero(video_source_id, "video source")?;
            require_nonzero(audio_source_id, "audio source")?;
            require_nonzero(frame_id, "frame generation")?;
            require_nonzero(video_length, "video length")?;
            require_nonzero(audio_length, "audio length")?;
            let encoded_length = video_length
                .checked_add(audio_length)
                .ok_or(MediaProtocolError::InvalidPayload("encoded length"))?;
            if audio_source_id != video_source_id.checked_add(1).unwrap_or_default()
                || encoded_length > MediaLimits::default().max_encoded_queue_bytes
            {
                return Err(MediaProtocolError::InvalidPayload("adaptive source"));
            }
            vec_u64(&mut payload, request_id);
            vec_u64(&mut payload, video_source_id);
            vec_u64(&mut payload, audio_source_id);
            vec_u64(&mut payload, frame_id);
            vec_u64(&mut payload, video_length);
            vec_u64(&mut payload, audio_length);
            BROWSER_DECODE_TRACKS
        }
        BrowserMediaMessage::AppendTracks {
            request_id,
            source_id,
            video_source_id,
            audio_source_id,
            video_length,
            audio_length,
        } => {
            require_nonzero(request_id, "append request")?;
            require_nonzero(source_id, "playback source")?;
            require_nonzero(video_source_id, "video source")?;
            require_nonzero(audio_source_id, "audio source")?;
            let encoded_length = video_length
                .checked_add(audio_length)
                .ok_or(MediaProtocolError::InvalidPayload("encoded length"))?;
            if audio_source_id != video_source_id.checked_add(1).unwrap_or_default()
                || encoded_length == 0
                || encoded_length > MediaLimits::default().max_encoded_queue_bytes
            {
                return Err(MediaProtocolError::InvalidPayload("adaptive append"));
            }
            for value in [
                request_id,
                source_id,
                video_source_id,
                audio_source_id,
                video_length,
                audio_length,
            ] {
                vec_u64(&mut payload, value);
            }
            BROWSER_APPEND_TRACKS
        }
        BrowserMediaMessage::AcknowledgeFrame {
            source_id,
            frame_id,
        } => {
            require_nonzero(source_id, "frame source")?;
            require_nonzero(frame_id, "frame generation")?;
            vec_u64(&mut payload, source_id);
            vec_u64(&mut payload, frame_id);
            BROWSER_ACKNOWLEDGE_FRAME
        }
        BrowserMediaMessage::RequestFrame {
            source_id,
            frame_id,
        } => {
            require_nonzero(source_id, "frame source")?;
            require_nonzero(frame_id, "frame generation")?;
            vec_u64(&mut payload, source_id);
            vec_u64(&mut payload, frame_id);
            BROWSER_REQUEST_FRAME
        }
        BrowserMediaMessage::SetPlayback {
            source_id,
            playing,
            volume_millis,
        } => {
            require_nonzero(source_id, "playback source")?;
            if volume_millis > 1_000 {
                return Err(MediaProtocolError::InvalidPayload("playback volume"));
            }
            vec_u64(&mut payload, source_id);
            boolean(&mut payload, playing);
            vec_u16(&mut payload, volume_millis);
            BROWSER_SET_PLAYBACK
        }
        BrowserMediaMessage::PlaybackState { source_id } => {
            require_nonzero(source_id, "playback source")?;
            vec_u64(&mut payload, source_id);
            BROWSER_PLAYBACK_STATE
        }
        BrowserMediaMessage::SeekPlayback {
            source_id,
            position_100ns,
        } => {
            require_nonzero(source_id, "playback source")?;
            if position_100ns > crate::limits::MAX_MEDIA_DURATION_100NS {
                return Err(MediaProtocolError::InvalidPayload("playback seek position"));
            }
            vec_u64(&mut payload, source_id);
            vec_u64(&mut payload, position_100ns);
            BROWSER_SEEK_PLAYBACK
        }
        BrowserMediaMessage::QueueGraphPcm {
            request_id,
            document_id,
            context_id,
            format,
            pcm,
        } => {
            require_nonzero(request_id, "graph PCM request")?;
            require_nonzero(document_id, "graph PCM document")?;
            require_nonzero(context_id, "graph PCM context")?;
            format.validate(pcm.len())?;
            vec_u64(&mut payload, request_id);
            vec_u64(&mut payload, document_id);
            vec_u64(&mut payload, context_id);
            super::wire::vec_u32(&mut payload, format.sample_rate);
            vec_u16(&mut payload, format.channels);
            vec_u16(&mut payload, pcm.len() as u16);
            payload.extend_from_slice(&pcm);
            BROWSER_QUEUE_GRAPH_PCM
        }
        BrowserMediaMessage::CloseGraphPcm {
            request_id,
            document_id,
            context_id,
        } => {
            require_nonzero(request_id, "graph PCM request")?;
            require_nonzero(document_id, "graph PCM document")?;
            require_nonzero(context_id, "graph PCM context")?;
            vec_u64(&mut payload, request_id);
            vec_u64(&mut payload, document_id);
            vec_u64(&mut payload, context_id);
            BROWSER_CLOSE_GRAPH_PCM
        }
        BrowserMediaMessage::LiveVideo(picture) => {
            super::live_video::encode_picture(&mut payload, picture)?;
            super::BROWSER_LIVE_VIDEO
        }
        BrowserMediaMessage::CloseLiveVideo { stream_id } => {
            require_nonzero(stream_id, "live video stream")?;
            vec_u64(&mut payload, stream_id);
            super::BROWSER_CLOSE_LIVE_VIDEO
        }
        BrowserMediaMessage::Test(command) => {
            encode_test(&mut payload, command);
            BROWSER_TEST
        }
    };
    Ok((kind, payload))
}

pub(super) fn worker(message: WorkerMediaMessage) -> Result<(u16, Vec<u8>), MediaProtocolError> {
    let mut payload = Vec::new();
    let kind = match message {
        WorkerMediaMessage::Ready { nonce, containment } => {
            payload.extend_from_slice(nonce.as_bytes());
            boolean(&mut payload, containment.app_container);
            boolean(&mut payload, containment.no_console_window);
            boolean(&mut payload, containment.minimal_environment);
            WORKER_READY
        }
        WorkerMediaMessage::Pong(token) => {
            vec_u64(&mut payload, token);
            WORKER_PONG
        }
        WorkerMediaMessage::ShutdownComplete => WORKER_SHUTDOWN_COMPLETE,
        WorkerMediaMessage::Capability { request_id, report } => {
            require_nonzero(request_id, "capability request")?;
            report.validate(MediaLimits::default())?;
            vec_u64(&mut payload, request_id);
            vec_i32(&mut payload, report.startup_hresult);
            vec_i32(&mut payload, report.h264_hresult);
            vec_i32(&mut payload, report.aac_hresult);
            vec_i32(&mut payload, report.flac_hresult);
            vec_u16(&mut payload, report.h264_decoders);
            vec_u16(&mut payload, report.aac_decoders);
            vec_u16(&mut payload, report.flac_decoders);
            vec_u64(&mut payload, report.probe_micros);
            WORKER_CAPABILITY
        }
        WorkerMediaMessage::Decoded {
            request_id,
            report,
            frame,
        } => {
            require_nonzero(request_id, "decode request")?;
            report.validate(MediaLimits::default())?;
            if frame.is_some() != (report.video_codec == MediaCodecFamily::H264) {
                return Err(MediaProtocolError::InvalidPayload(
                    "decoded video frame presence",
                ));
            }
            if let Some(frame) = frame {
                frame
                    .validate()
                    .map_err(|_| MediaProtocolError::InvalidPayload("video frame metadata"))?;
            }
            vec_u64(&mut payload, request_id);
            vec_u64(&mut payload, report.encoded_bytes);
            vec_u16(&mut payload, report.video_codec.wire_code());
            vec_u16(&mut payload, report.audio_codec.wire_code());
            vec_i32(&mut payload, report.source_reader_hresult);
            vec_i32(&mut payload, report.video_decode_hresult);
            vec_i32(&mut payload, report.audio_decode_hresult);
            super::wire::vec_u32(&mut payload, report.video_width);
            super::wire::vec_u32(&mut payload, report.video_height);
            super::wire::vec_u32(&mut payload, report.audio_sample_rate);
            vec_u16(&mut payload, report.audio_channels);
            super::wire::vec_u32(&mut payload, report.video_samples);
            super::wire::vec_u32(&mut payload, report.audio_samples);
            vec_u64(&mut payload, report.video_decoded_bytes);
            vec_u64(&mut payload, report.audio_decoded_bytes);
            vec_i64(&mut payload, report.video_first_timestamp_100ns);
            vec_i64(&mut payload, report.video_last_timestamp_100ns);
            vec_i64(&mut payload, report.audio_first_timestamp_100ns);
            vec_i64(&mut payload, report.audio_last_timestamp_100ns);
            vec_u64(&mut payload, report.duration_100ns);
            vec_u64(&mut payload, report.decode_micros);
            super::wire::encode_buffered(&mut payload, report.buffered);
            boolean(&mut payload, frame.is_some());
            if let Some(frame) = frame {
                encode_frame_metadata(&mut payload, frame);
            }
            WORKER_DECODED
        }
        WorkerMediaMessage::Appended {
            buffered,
            request_id,
            source_id,
            encoded_bytes,
            duration_100ns,
        } => {
            require_nonzero(request_id, "append request")?;
            require_nonzero(source_id, "playback source")?;
            require_nonzero(encoded_bytes, "encoded length")?;
            require_nonzero(duration_100ns, "media duration")?;
            buffered.validate()?;
            if encoded_bytes > MediaLimits::default().max_encoded_bytes
                || duration_100ns > crate::limits::MAX_MEDIA_DURATION_100NS
                || buffered.end_100ns() > duration_100ns
            {
                return Err(MediaProtocolError::InvalidPayload("adaptive append report"));
            }
            vec_u64(&mut payload, request_id);
            vec_u64(&mut payload, source_id);
            vec_u64(&mut payload, encoded_bytes);
            vec_u64(&mut payload, duration_100ns);
            super::wire::encode_buffered(&mut payload, buffered);
            WORKER_APPENDED
        }
        WorkerMediaMessage::DecodeFailed { request_id, error } => {
            require_nonzero(request_id, "decode request")?;
            if error.is_empty() || error.len() > crate::limits::MAX_MEDIA_FAILURE_BYTES {
                return Err(MediaProtocolError::InvalidPayload("media failure text"));
            }
            vec_u64(&mut payload, request_id);
            vec_u16(&mut payload, error.len() as u16);
            payload.extend_from_slice(error.as_bytes());
            WORKER_DECODE_FAILED
        }
        WorkerMediaMessage::FrameAcknowledged {
            source_id,
            frame_id,
        } => {
            require_nonzero(source_id, "frame source")?;
            require_nonzero(frame_id, "frame generation")?;
            vec_u64(&mut payload, source_id);
            vec_u64(&mut payload, frame_id);
            WORKER_FRAME_ACKNOWLEDGED
        }
        WorkerMediaMessage::FrameReady { frame } => {
            frame
                .validate()
                .map_err(|_| MediaProtocolError::InvalidPayload("video frame metadata"))?;
            encode_frame_metadata(&mut payload, frame);
            WORKER_FRAME_READY
        }
        WorkerMediaMessage::EndOfStream { source_id } => {
            require_nonzero(source_id, "frame source")?;
            vec_u64(&mut payload, source_id);
            WORKER_END_OF_STREAM
        }
        WorkerMediaMessage::PlaybackState(state) => {
            state.validate()?;
            vec_u64(&mut payload, state.source_id);
            vec_u64(&mut payload, state.position_100ns);
            vec_u64(&mut payload, state.duration_100ns);
            boolean(&mut payload, state.playing);
            boolean(&mut payload, state.ended);
            WORKER_PLAYBACK_STATE
        }
        WorkerMediaMessage::GraphPcmStatus {
            request_id,
            status,
            health,
        } => {
            require_nonzero(request_id, "graph PCM request")?;
            health.validate()?;
            vec_u64(&mut payload, request_id);
            payload.push(status as u8);
            vec_u64(&mut payload, health.submitted_frames);
            vec_u64(&mut payload, health.played_frames);
            vec_u64(&mut payload, health.underruns);
            boolean(&mut payload, health.playing);
            WORKER_GRAPH_PCM_STATUS
        }
        WorkerMediaMessage::LiveVideoChunk(chunk) => {
            super::live_video::encode_chunk(&mut payload, chunk)?;
            super::WORKER_LIVE_VIDEO_CHUNK
        }
        WorkerMediaMessage::Restrictions(report) => {
            boolean(&mut payload, report.child_launch_denied);
            boolean(&mut payload, report.loopback_denied);
            boolean(&mut payload, report.internet_denied);
            vec_i32(&mut payload, report.child_error);
            vec_i32(&mut payload, report.loopback_error);
            vec_i32(&mut payload, report.internet_error);
            WORKER_RESTRICTIONS
        }
    };
    Ok((kind, payload))
}
