use super::checks;
use super::wire::{Cursor, decode_limits, decode_test};
use super::{
    BROWSER_ACKNOWLEDGE_FRAME, BROWSER_APPEND_TRACKS, BROWSER_CLOSE_GRAPH_PCM,
    BROWSER_CLOSE_LIVE_VIDEO, BROWSER_DECODE_SOURCE, BROWSER_DECODE_TRACKS, BROWSER_HELLO,
    BROWSER_LIVE_VIDEO, BROWSER_PING, BROWSER_PLAYBACK_STATE, BROWSER_PROBE,
    BROWSER_QUEUE_GRAPH_PCM, BROWSER_REQUEST_FRAME, BROWSER_SEEK_PLAYBACK, BROWSER_SET_PLAYBACK,
    BROWSER_SHUTDOWN, BROWSER_TEST, MediaProtocolError,
};
use crate::media_protocol::{BrowserMediaMessage, GraphPcmFormat, Nonce};

mod worker;
pub(super) use worker::worker;

pub(super) fn browser(
    kind: u16,
    payload: &[u8],
) -> Result<BrowserMediaMessage, MediaProtocolError> {
    let mut cursor = Cursor::new(payload);
    let message = match kind {
        BROWSER_DECODE_SOURCE | BROWSER_DECODE_TRACKS | BROWSER_APPEND_TRACKS => {
            source_command(kind, &mut cursor)
        }
        BROWSER_ACKNOWLEDGE_FRAME
        | BROWSER_REQUEST_FRAME
        | BROWSER_SET_PLAYBACK
        | BROWSER_PLAYBACK_STATE
        | BROWSER_SEEK_PLAYBACK => playback_command(kind, &mut cursor),
        BROWSER_QUEUE_GRAPH_PCM
        | BROWSER_CLOSE_GRAPH_PCM
        | BROWSER_LIVE_VIDEO
        | BROWSER_CLOSE_LIVE_VIDEO => live_command(kind, &mut cursor),
        _ => process_command(kind, &mut cursor),
    }?;
    cursor.finish()?;
    if let BrowserMediaMessage::Hello { limits, .. } = message {
        limits.validate()?;
    }
    Ok(message)
}

fn process_command(
    kind: u16,
    cursor: &mut Cursor<'_>,
) -> Result<BrowserMediaMessage, MediaProtocolError> {
    Ok(match kind {
        BROWSER_HELLO => BrowserMediaMessage::Hello {
            nonce: Nonce::new(cursor.array()?),
            limits: decode_limits(cursor)?,
        },
        BROWSER_PING => BrowserMediaMessage::Ping(cursor.u64()?),
        BROWSER_SHUTDOWN => BrowserMediaMessage::Shutdown,
        BROWSER_PROBE => BrowserMediaMessage::Probe {
            request_id: cursor.nonzero_u64("probe request")?,
        },
        BROWSER_TEST => BrowserMediaMessage::Test(decode_test(cursor)?),
        _ => return Err(MediaProtocolError::UnexpectedMessage(kind)),
    })
}

fn source_command(
    kind: u16,
    cursor: &mut Cursor<'_>,
) -> Result<BrowserMediaMessage, MediaProtocolError> {
    match kind {
        BROWSER_DECODE_SOURCE => decode_source(cursor),
        BROWSER_DECODE_TRACKS => decode_tracks(cursor),
        BROWSER_APPEND_TRACKS => append_tracks(cursor),
        _ => Err(MediaProtocolError::UnexpectedMessage(kind)),
    }
}

fn decode_source(cursor: &mut Cursor<'_>) -> Result<BrowserMediaMessage, MediaProtocolError> {
    let [request_id, source_id, frame_id, encoded_length] = cursor.nonzero_u64s([
        "decode request",
        "media source",
        "frame generation",
        "encoded length",
    ])?;
    checks::encoded_length(encoded_length)?;
    Ok(BrowserMediaMessage::DecodeSource {
        request_id,
        source_id,
        frame_id,
        encoded_length,
    })
}

fn decode_tracks(cursor: &mut Cursor<'_>) -> Result<BrowserMediaMessage, MediaProtocolError> {
    let [
        request_id,
        video_source_id,
        audio_source_id,
        frame_id,
        video_length,
        audio_length,
    ] = cursor.nonzero_u64s([
        "decode request",
        "video source",
        "audio source",
        "frame generation",
        "video length",
        "audio length",
    ])?;
    checks::adaptive_sources(
        [video_source_id, audio_source_id],
        [video_length, audio_length],
        "adaptive source",
    )?;
    Ok(BrowserMediaMessage::DecodeTracks {
        request_id,
        video_source_id,
        audio_source_id,
        frame_id,
        video_length,
        audio_length,
    })
}

fn append_tracks(cursor: &mut Cursor<'_>) -> Result<BrowserMediaMessage, MediaProtocolError> {
    let [request_id, source_id, video_source_id, audio_source_id] = cursor.nonzero_u64s([
        "append request",
        "playback source",
        "video source",
        "audio source",
    ])?;
    let video_length = cursor.u64()?;
    let audio_length = cursor.u64()?;
    checks::adaptive_sources(
        [video_source_id, audio_source_id],
        [video_length, audio_length],
        "adaptive append",
    )?;
    let retain_from_100ns = cursor.u64()?;
    checks::seek_position(retain_from_100ns)?;
    Ok(BrowserMediaMessage::AppendTracks {
        retain_from_100ns,
        request_id,
        source_id,
        video_source_id,
        audio_source_id,
        video_length,
        audio_length,
    })
}

fn playback_command(
    kind: u16,
    cursor: &mut Cursor<'_>,
) -> Result<BrowserMediaMessage, MediaProtocolError> {
    Ok(match kind {
        BROWSER_ACKNOWLEDGE_FRAME => {
            let [source_id, frame_id] =
                cursor.nonzero_u64s(["frame source", "frame generation"])?;
            BrowserMediaMessage::AcknowledgeFrame {
                source_id,
                frame_id,
            }
        }
        BROWSER_REQUEST_FRAME => {
            let [source_id, frame_id] =
                cursor.nonzero_u64s(["frame source", "frame generation"])?;
            BrowserMediaMessage::RequestFrame {
                source_id,
                frame_id,
            }
        }
        BROWSER_SET_PLAYBACK => return set_playback(cursor),
        BROWSER_PLAYBACK_STATE => BrowserMediaMessage::PlaybackState {
            source_id: cursor.nonzero_u64("playback source")?,
        },
        BROWSER_SEEK_PLAYBACK => return seek_playback(cursor),
        _ => return Err(MediaProtocolError::UnexpectedMessage(kind)),
    })
}

fn set_playback(cursor: &mut Cursor<'_>) -> Result<BrowserMediaMessage, MediaProtocolError> {
    let source_id = cursor.nonzero_u64("playback source")?;
    let playing = cursor.boolean()?;
    let volume_millis = cursor.u16()?;
    checks::volume(volume_millis)?;
    Ok(BrowserMediaMessage::SetPlayback {
        source_id,
        playing,
        volume_millis,
    })
}

fn seek_playback(cursor: &mut Cursor<'_>) -> Result<BrowserMediaMessage, MediaProtocolError> {
    let source_id = cursor.nonzero_u64("playback source")?;
    let position_100ns = cursor.u64()?;
    checks::seek_position(position_100ns)?;
    Ok(BrowserMediaMessage::SeekPlayback {
        source_id,
        position_100ns,
    })
}

/// Decodes commands for audio and video that a page produces while it runs.
fn live_command(
    kind: u16,
    cursor: &mut Cursor<'_>,
) -> Result<BrowserMediaMessage, MediaProtocolError> {
    Ok(match kind {
        BROWSER_QUEUE_GRAPH_PCM => return queue_graph_pcm(cursor),
        BROWSER_CLOSE_GRAPH_PCM => {
            let [request_id, document_id, context_id] = graph_pcm_ids(cursor)?;
            BrowserMediaMessage::CloseGraphPcm {
                request_id,
                document_id,
                context_id,
            }
        }
        BROWSER_LIVE_VIDEO => {
            BrowserMediaMessage::LiveVideo(super::live_video::decode_picture(cursor)?)
        }
        BROWSER_CLOSE_LIVE_VIDEO => BrowserMediaMessage::CloseLiveVideo {
            stream_id: cursor.nonzero_u64("live video stream")?,
        },
        _ => return Err(MediaProtocolError::UnexpectedMessage(kind)),
    })
}

fn graph_pcm_ids(cursor: &mut Cursor<'_>) -> Result<[u64; 3], MediaProtocolError> {
    cursor.nonzero_u64s([
        "graph PCM request",
        "graph PCM document",
        "graph PCM context",
    ])
}

fn queue_graph_pcm(cursor: &mut Cursor<'_>) -> Result<BrowserMediaMessage, MediaProtocolError> {
    let [request_id, document_id, context_id] = graph_pcm_ids(cursor)?;
    let format = GraphPcmFormat {
        sample_rate: cursor.u32()?,
        channels: cursor.u16()?,
    };
    let length = usize::from(cursor.u16()?);
    format.validate(length)?;
    let pcm = cursor.take(length)?.to_vec();
    Ok(BrowserMediaMessage::QueueGraphPcm {
        request_id,
        document_id,
        context_id,
        format,
        pcm,
    })
}
