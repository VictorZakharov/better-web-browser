//! Pictures of live connections, which need neither a clock nor an acknowledgement.

use super::*;
use crate::media_data_protocol::MediaSourceId;
use crate::media_process::backend::{LiveVideo, LiveVideoResult};
use crate::media_protocol::{
    LiveVideoChunk, LiveVideoPicture, MAX_LIVE_VIDEO_CHUNK_BYTES, MediaPixelFormat,
    MediaVideoFrameMetadata,
};

/// Answers with one picture, or with chunks up to the one that says it is the last.
pub(super) fn process(
    live: &mut LiveVideo,
    picture: LiveVideoPicture,
    data: &mut MediaDataReader<File>,
    frames: &mut DecodedFrameWriter<File>,
    writer: &mut MediaFrameWriter<File>,
) -> Result<(), String> {
    let request_id = picture.request_id;
    let source = MediaSourceId::new(request_id).map_err(|error| error.to_string())?;
    // Without its data the pipe is out of step, which ends the process.
    let bytes = data
        .read_source(source, picture.length)
        .map_err(|error| format!("read live picture: {error}"))?;
    let mut send = |message| {
        writer
            .send_worker(&message)
            .map_err(|error| error.to_string())
    };
    let (key_frame, bytes) = match live.process(picture, &bytes) {
        Err(error) => {
            return send(WorkerMediaMessage::DecodeFailed {
                request_id,
                error: bounded_media_failure(error),
            });
        }
        Ok(LiveVideoResult::Decoded(decoded)) => {
            let frame = MediaVideoFrameMetadata {
                source_id: picture.stream_id,
                frame_id: request_id,
                timestamp_100ns: picture.timestamp_100ns as i64,
                duration_100ns: 333_333,
                width: decoded.width,
                height: decoded.height,
                stride: decoded.width,
                format: MediaPixelFormat::Nv12,
                data_length: decoded.nv12.len() as u64,
            };
            send(WorkerMediaMessage::FrameReady { frame })?;
            return frames
                .send_frame(frame, &decoded.nv12)
                .map_err(|error| format!("send live picture: {error}"));
        }
        Ok(LiveVideoResult::Nothing) => (false, Vec::new()),
        Ok(LiveVideoResult::Encoded { key_frame, bytes }) => (key_frame, bytes),
    };
    let mut chunks = bytes.chunks(MAX_LIVE_VIDEO_CHUNK_BYTES).peekable();
    loop {
        let bytes = chunks.next().unwrap_or_default().to_vec();
        let last = chunks.peek().is_none();
        send(WorkerMediaMessage::LiveVideoChunk(LiveVideoChunk {
            request_id,
            key_frame,
            last,
            bytes,
        }))?;
        if last {
            return Ok(());
        }
    }
}
