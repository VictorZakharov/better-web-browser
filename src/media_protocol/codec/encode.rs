use super::checks;
use super::wire::{
    boolean, encode_limits, encode_test, vec_nonzero_u64s, vec_u16, vec_u32, vec_u64,
};
use super::{
    BROWSER_ACKNOWLEDGE_FRAME, BROWSER_APPEND_TRACKS, BROWSER_CLOSE_GRAPH_PCM,
    BROWSER_CLOSE_LIVE_VIDEO, BROWSER_DECODE_SOURCE, BROWSER_DECODE_TRACKS, BROWSER_HELLO,
    BROWSER_LIVE_VIDEO, BROWSER_PING, BROWSER_PLAYBACK_STATE, BROWSER_PROBE,
    BROWSER_QUEUE_GRAPH_PCM, BROWSER_REQUEST_FRAME, BROWSER_SEEK_PLAYBACK, BROWSER_SET_PLAYBACK,
    BROWSER_SHUTDOWN, BROWSER_TEST, MediaProtocolError,
};
use crate::media_protocol::{BrowserMediaMessage, GraphPcmFormat, MediaLimits, Nonce};

mod worker;
pub(super) use worker::worker;

pub(super) fn browser(message: BrowserMediaMessage) -> Result<(u16, Vec<u8>), MediaProtocolError> {
    let mut payload = Vec::new();
    let output = &mut payload;
    let kind = match message {
        BrowserMediaMessage::Hello { nonce, limits } => hello(output, nonce, limits),
        BrowserMediaMessage::Ping(token) => {
            vec_u64(output, token);
            Ok(BROWSER_PING)
        }
        BrowserMediaMessage::Shutdown => Ok(BROWSER_SHUTDOWN),
        BrowserMediaMessage::Probe { request_id } => {
            identifiers(output, BROWSER_PROBE, [(request_id, "probe request")])
        }
        BrowserMediaMessage::DecodeSource {
            request_id,
            source_id,
            frame_id,
            encoded_length,
        } => decode_source(output, [request_id, source_id, frame_id, encoded_length]),
        BrowserMediaMessage::DecodeTracks {
            request_id,
            video_source_id,
            audio_source_id,
            frame_id,
            video_length,
            audio_length,
        } => decode_tracks(
            output,
            [request_id, frame_id],
            [video_source_id, audio_source_id],
            [video_length, audio_length],
        ),
        BrowserMediaMessage::AppendTracks {
            request_id,
            source_id,
            video_source_id,
            audio_source_id,
            video_length,
            audio_length,
            retain_from_100ns,
        } => append_tracks(
            output,
            [request_id, source_id],
            [video_source_id, audio_source_id],
            [video_length, audio_length],
            retain_from_100ns,
        ),
        BrowserMediaMessage::AcknowledgeFrame {
            source_id,
            frame_id,
        } => frame(output, BROWSER_ACKNOWLEDGE_FRAME, source_id, frame_id),
        BrowserMediaMessage::RequestFrame {
            source_id,
            frame_id,
        } => frame(output, BROWSER_REQUEST_FRAME, source_id, frame_id),
        BrowserMediaMessage::SetPlayback {
            source_id,
            playing,
            volume_millis,
        } => set_playback(output, source_id, playing, volume_millis),
        BrowserMediaMessage::PlaybackState { source_id } => identifiers(
            output,
            BROWSER_PLAYBACK_STATE,
            [(source_id, "playback source")],
        ),
        BrowserMediaMessage::SeekPlayback {
            source_id,
            position_100ns,
        } => seek_playback(output, source_id, position_100ns),
        BrowserMediaMessage::QueueGraphPcm {
            request_id,
            document_id,
            context_id,
            format,
            pcm,
        } => queue_graph_pcm(output, [request_id, document_id, context_id], format, &pcm),
        BrowserMediaMessage::CloseGraphPcm {
            request_id,
            document_id,
            context_id,
        } => graph_pcm(
            output,
            BROWSER_CLOSE_GRAPH_PCM,
            [request_id, document_id, context_id],
        ),
        BrowserMediaMessage::LiveVideo(picture) => {
            super::live_video::encode_picture(output, picture).map(|()| BROWSER_LIVE_VIDEO)
        }
        BrowserMediaMessage::CloseLiveVideo { stream_id } => identifiers(
            output,
            BROWSER_CLOSE_LIVE_VIDEO,
            [(stream_id, "live video stream")],
        ),
        BrowserMediaMessage::Test(command) => {
            encode_test(output, command);
            Ok(BROWSER_TEST)
        }
    }?;
    Ok((kind, payload))
}

/// Encodes a message that consists only of required identifiers.
fn identifiers<const N: usize>(
    payload: &mut Vec<u8>,
    kind: u16,
    values: [(u64, &'static str); N],
) -> Result<u16, MediaProtocolError> {
    vec_nonzero_u64s(payload, values)?;
    Ok(kind)
}

fn hello(
    payload: &mut Vec<u8>,
    nonce: Nonce,
    limits: MediaLimits,
) -> Result<u16, MediaProtocolError> {
    limits.validate()?;
    payload.extend_from_slice(nonce.as_bytes());
    encode_limits(payload, limits);
    Ok(BROWSER_HELLO)
}

fn decode_source(
    payload: &mut Vec<u8>,
    [request_id, source_id, frame_id, encoded_length]: [u64; 4],
) -> Result<u16, MediaProtocolError> {
    vec_nonzero_u64s(
        payload,
        [
            (request_id, "decode request"),
            (source_id, "media source"),
            (frame_id, "frame generation"),
            (encoded_length, "encoded length"),
        ],
    )?;
    checks::encoded_length(encoded_length)?;
    Ok(BROWSER_DECODE_SOURCE)
}

fn decode_tracks(
    payload: &mut Vec<u8>,
    [request_id, frame_id]: [u64; 2],
    sources: [u64; 2],
    lengths: [u64; 2],
) -> Result<u16, MediaProtocolError> {
    vec_nonzero_u64s(
        payload,
        [
            (request_id, "decode request"),
            (sources[0], "video source"),
            (sources[1], "audio source"),
            (frame_id, "frame generation"),
            (lengths[0], "video length"),
            (lengths[1], "audio length"),
        ],
    )?;
    checks::adaptive_sources(sources, lengths, "adaptive source")?;
    Ok(BROWSER_DECODE_TRACKS)
}

fn append_tracks(
    payload: &mut Vec<u8>,
    [request_id, source_id]: [u64; 2],
    sources: [u64; 2],
    lengths: [u64; 2],
    retain_from_100ns: u64,
) -> Result<u16, MediaProtocolError> {
    vec_nonzero_u64s(
        payload,
        [
            (request_id, "append request"),
            (source_id, "playback source"),
            (sources[0], "video source"),
            (sources[1], "audio source"),
        ],
    )?;
    checks::adaptive_sources(sources, lengths, "adaptive append")?;
    vec_u64(payload, lengths[0]);
    vec_u64(payload, lengths[1]);
    checks::seek_position(retain_from_100ns)?;
    vec_u64(payload, retain_from_100ns);
    Ok(BROWSER_APPEND_TRACKS)
}

fn frame(
    payload: &mut Vec<u8>,
    kind: u16,
    source_id: u64,
    frame_id: u64,
) -> Result<u16, MediaProtocolError> {
    identifiers(
        payload,
        kind,
        [(source_id, "frame source"), (frame_id, "frame generation")],
    )
}

fn set_playback(
    payload: &mut Vec<u8>,
    source_id: u64,
    playing: bool,
    volume_millis: u16,
) -> Result<u16, MediaProtocolError> {
    vec_nonzero_u64s(payload, [(source_id, "playback source")])?;
    checks::volume(volume_millis)?;
    boolean(payload, playing);
    vec_u16(payload, volume_millis);
    Ok(BROWSER_SET_PLAYBACK)
}

fn seek_playback(
    payload: &mut Vec<u8>,
    source_id: u64,
    position_100ns: u64,
) -> Result<u16, MediaProtocolError> {
    vec_nonzero_u64s(payload, [(source_id, "playback source")])?;
    checks::seek_position(position_100ns)?;
    vec_u64(payload, position_100ns);
    Ok(BROWSER_SEEK_PLAYBACK)
}

fn graph_pcm(
    payload: &mut Vec<u8>,
    kind: u16,
    [request_id, document_id, context_id]: [u64; 3],
) -> Result<u16, MediaProtocolError> {
    identifiers(
        payload,
        kind,
        [
            (request_id, "graph PCM request"),
            (document_id, "graph PCM document"),
            (context_id, "graph PCM context"),
        ],
    )
}

fn queue_graph_pcm(
    payload: &mut Vec<u8>,
    ids: [u64; 3],
    format: GraphPcmFormat,
    pcm: &[u8],
) -> Result<u16, MediaProtocolError> {
    let kind = graph_pcm(payload, BROWSER_QUEUE_GRAPH_PCM, ids)?;
    format.validate(pcm.len())?;
    vec_u32(payload, format.sample_rate);
    vec_u16(payload, format.channels);
    vec_u16(payload, pcm.len() as u16);
    payload.extend_from_slice(pcm);
    Ok(kind)
}
