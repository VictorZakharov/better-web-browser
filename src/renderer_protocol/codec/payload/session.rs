//! Session frames: the handshake, liveness, shutdown, failures and process policy.

use super::super::{get_u16, get_u32, get_u64};
use super::{policy, test_command};
use crate::renderer_protocol::message::NONCE_LENGTH;
use crate::renderer_protocol::{
    BrowserMessage, BrowsingContextId, ContainmentReport, MAX_CONTROL_PAYLOAD, MAX_FRAME_PAYLOAD,
    Nonce, ProtocolError, RendererDiagnostic, RendererLimits, RendererMessage, RestrictionReport,
};

pub(super) fn encode_browser(message: &BrowserMessage) -> Result<(u16, Vec<u8>), ProtocolError> {
    let mut payload = Vec::new();
    let kind = match message {
        BrowserMessage::GpuCanvasPolicy { document, enabled } => {
            return policy::encode_gpu_canvas(*document, *enabled);
        }
        BrowserMessage::AccessibilityPolicy { enabled } => {
            return policy::encode_accessibility(*enabled);
        }
        BrowserMessage::Hello {
            nonce,
            context,
            limits,
        } => {
            payload.extend_from_slice(nonce.as_bytes());
            push_u64(&mut payload, context.get());
            push_u32(&mut payload, limits.max_control_payload);
            push_u32(&mut payload, limits.max_frame_payload);
            push_u32(&mut payload, limits.heartbeat_millis);
            1
        }
        BrowserMessage::Ping(token) => {
            push_u64(&mut payload, *token);
            3
        }
        BrowserMessage::Shutdown => 5,
        BrowserMessage::ProtocolFailure(text) => {
            payload = encode_text(text)?;
            7
        }
        BrowserMessage::Test(command) => return Ok((0x8001, test_command::encode(*command))),
        _ => return Err(ProtocolError::InvalidPayload("browser session message")),
    };
    Ok((kind, payload))
}

pub(super) fn decode_browser(kind: u16, payload: &[u8]) -> Result<BrowserMessage, ProtocolError> {
    match kind {
        policy::GPU_CANVAS => policy::decode_gpu_canvas(payload),
        policy::ACCESSIBILITY => policy::decode_accessibility(payload),
        1 => decode_hello(payload),
        3 => require_length(payload, 8).map(|()| BrowserMessage::Ping(get_u64(payload))),
        5 => require_length(payload, 0).map(|()| BrowserMessage::Shutdown),
        7 => decode_text(payload).map(BrowserMessage::ProtocolFailure),
        0x8001 => test_command::decode(payload).map(BrowserMessage::Test),
        _ => Err(ProtocolError::UnexpectedMessage(kind)),
    }
}

fn decode_hello(payload: &[u8]) -> Result<BrowserMessage, ProtocolError> {
    require_length(payload, NONCE_LENGTH + 20)?;
    let nonce = nonce_from(&payload[..NONCE_LENGTH])?;
    let context = BrowsingContextId::new(get_u64(&payload[32..40]))?;
    let limits = RendererLimits {
        max_control_payload: get_u32(&payload[40..44]),
        max_frame_payload: get_u32(&payload[44..48]),
        heartbeat_millis: get_u32(&payload[48..52]),
    };
    if !valid_limits(&limits) {
        return Err(ProtocolError::InvalidPayload("renderer limits"));
    }
    Ok(BrowserMessage::Hello {
        nonce,
        context,
        limits,
    })
}

fn valid_limits(limits: &RendererLimits) -> bool {
    limits.max_control_payload != 0
        && limits.max_control_payload as usize <= MAX_CONTROL_PAYLOAD
        && limits.max_frame_payload >= limits.max_control_payload
        && limits.max_frame_payload as usize <= MAX_FRAME_PAYLOAD
        && limits.heartbeat_millis != 0
}

pub(super) fn encode_renderer(message: &RendererMessage) -> Result<(u16, Vec<u8>), ProtocolError> {
    let mut payload = Vec::new();
    let kind = match message {
        RendererMessage::Ready {
            nonce,
            context,
            containment,
        } => {
            payload.extend_from_slice(nonce.as_bytes());
            push_u64(&mut payload, context.get());
            payload.push(containment.app_container.into());
            payload.push(containment.no_console_window.into());
            payload.push(containment.minimal_environment.into());
            2
        }
        RendererMessage::Pong(token) => {
            push_u64(&mut payload, *token);
            4
        }
        RendererMessage::ShutdownComplete => 6,
        RendererMessage::Diagnostic(diagnostic) => {
            push_u16(&mut payload, diagnostic.code);
            payload.extend_from_slice(&encode_text(&diagnostic.text)?);
            8
        }
        RendererMessage::Restrictions(report) => {
            payload.push(report.child_launch_denied.into());
            payload.push(report.loopback_denied.into());
            payload.push(report.internet_denied.into());
            payload.push(0);
            push_i32(&mut payload, report.child_error);
            push_i32(&mut payload, report.loopback_error);
            push_i32(&mut payload, report.internet_error);
            0x8002
        }
        _ => return Err(ProtocolError::InvalidPayload("renderer session message")),
    };
    Ok((kind, payload))
}

pub(super) fn decode_renderer(kind: u16, payload: &[u8]) -> Result<RendererMessage, ProtocolError> {
    match kind {
        2 => decode_ready(payload),
        4 => require_length(payload, 8).map(|()| RendererMessage::Pong(get_u64(payload))),
        6 => require_length(payload, 0).map(|()| RendererMessage::ShutdownComplete),
        8 => decode_diagnostic(payload),
        0x8002 => decode_restrictions(payload),
        _ => Err(ProtocolError::UnexpectedMessage(kind)),
    }
}

fn decode_ready(payload: &[u8]) -> Result<RendererMessage, ProtocolError> {
    require_length(payload, NONCE_LENGTH + 11)?;
    Ok(RendererMessage::Ready {
        nonce: nonce_from(&payload[..NONCE_LENGTH])?,
        context: BrowsingContextId::new(get_u64(&payload[32..40]))?,
        containment: ContainmentReport {
            app_container: boolean(payload[40])?,
            no_console_window: boolean(payload[41])?,
            minimal_environment: boolean(payload[42])?,
        },
    })
}

fn decode_diagnostic(payload: &[u8]) -> Result<RendererMessage, ProtocolError> {
    if payload.len() < 2 {
        return Err(ProtocolError::InvalidPayload("diagnostic"));
    }
    let diagnostic = RendererDiagnostic::new(get_u16(payload), decode_text(&payload[2..])?)?;
    Ok(RendererMessage::Diagnostic(diagnostic))
}

fn decode_restrictions(payload: &[u8]) -> Result<RendererMessage, ProtocolError> {
    require_length(payload, 16)?;
    if payload[3] != 0 {
        return Err(ProtocolError::InvalidPayload("restriction reserved byte"));
    }
    Ok(RendererMessage::Restrictions(RestrictionReport {
        child_launch_denied: boolean(payload[0])?,
        loopback_denied: boolean(payload[1])?,
        internet_denied: boolean(payload[2])?,
        child_error: get_i32(&payload[4..8]),
        loopback_error: get_i32(&payload[8..12]),
        internet_error: get_i32(&payload[12..16]),
    }))
}

fn nonce_from(bytes: &[u8]) -> Result<Nonce, ProtocolError> {
    let bytes: [u8; NONCE_LENGTH] = bytes
        .try_into()
        .map_err(|_| ProtocolError::InvalidPayload("nonce"))?;
    Ok(Nonce::new(bytes))
}

fn encode_text(text: &str) -> Result<Vec<u8>, ProtocolError> {
    if text.len() > MAX_CONTROL_PAYLOAD {
        return Err(ProtocolError::PayloadTooLarge(text.len() as u32));
    }
    Ok(text.as_bytes().to_vec())
}

fn decode_text(bytes: &[u8]) -> Result<String, ProtocolError> {
    String::from_utf8(bytes.to_vec()).map_err(|_| ProtocolError::InvalidUtf8)
}

fn boolean(value: u8) -> Result<bool, ProtocolError> {
    match value {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(ProtocolError::InvalidPayload("boolean")),
    }
}

fn require_length(payload: &[u8], expected: usize) -> Result<(), ProtocolError> {
    if payload.len() == expected {
        Ok(())
    } else {
        Err(ProtocolError::InvalidPayload("message length"))
    }
}

fn push_u16(output: &mut Vec<u8>, value: u16) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn push_u64(output: &mut Vec<u8>, value: u64) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn push_i32(output: &mut Vec<u8>, value: i32) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn get_i32(input: &[u8]) -> i32 {
    i32::from_le_bytes(input[..4].try_into().expect("validated i32 slice"))
}
