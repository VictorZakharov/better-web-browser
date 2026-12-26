use crate::limits::MAX_RENDERER_TEXT_INPUT_BYTES;
use crate::renderer_protocol::input::*;
use crate::renderer_protocol::wire::{WireReader, WireWriter};
use crate::renderer_protocol::{BrowserMessage, DocumentId, ProtocolError, RendererMessage};

mod document_input;
mod tags;
mod text;
use tags::{decode_selection_direction, selection_direction_tag};

pub(super) fn encode_browser_input(
    message: &BrowserMessage,
) -> Result<(u16, Vec<u8>), ProtocolError> {
    let mut writer = WireWriter::new();
    let kind = match message {
        BrowserMessage::Input(input) => document_input::encode(&mut writer, input)?,
        BrowserMessage::PresentationAcknowledged(acknowledgement) => {
            let acknowledgement = acknowledgement.validate()?;
            writer.u64(acknowledgement.document.get());
            writer.u64(acknowledgement.revision);
            writer.bool(acknowledgement.presented);
            writer.bool(acknowledgement.controls_applied);
            0x014d
        }
        BrowserMessage::FullscreenResponse(response) => {
            let response = response.validate()?;
            writer.u64(response.document.get());
            writer.u64(response.request_id);
            writer.u8(fullscreen_disposition_tag(response.disposition));
            0x014f
        }
        BrowserMessage::PointerLockResponse(response) => {
            let response = response.validate()?;
            writer.u64(response.document.get());
            writer.u64(response.request_id);
            writer.u8(pointer_lock_disposition_tag(response.disposition));
            0x0153
        }
        _ => return Err(ProtocolError::InvalidPayload("browser input message")),
    };
    Ok((kind, writer.finish()))
}

pub(super) fn decode_browser_input(
    kind: u16,
    payload: &[u8],
) -> Result<BrowserMessage, ProtocolError> {
    let mut reader = WireReader::new(payload);
    let document = reader.document()?;
    let message = match kind {
        0x014d => decode_acknowledgement(&mut reader, document),
        0x014f => decode_fullscreen_response(&mut reader, document),
        0x0153 => decode_pointer_lock_response(&mut reader, document),
        _ => document_input::decode(kind, &mut reader, document).map(BrowserMessage::Input),
    }?;
    reader.finish()?;
    Ok(message)
}

fn decode_acknowledgement(
    reader: &mut WireReader<'_>,
    document: DocumentId,
) -> Result<BrowserMessage, ProtocolError> {
    PresentationAcknowledgement {
        document,
        revision: reader.u64()?,
        presented: reader.bool()?,
        controls_applied: reader.bool()?,
    }
    .validate()
    .map(BrowserMessage::PresentationAcknowledged)
}

fn decode_fullscreen_response(
    reader: &mut WireReader<'_>,
    document: DocumentId,
) -> Result<BrowserMessage, ProtocolError> {
    FullscreenResponse {
        document,
        request_id: reader.u64()?,
        disposition: reader.u8().and_then(decode_fullscreen_disposition)?,
    }
    .validate()
    .map(BrowserMessage::FullscreenResponse)
}

fn decode_pointer_lock_response(
    reader: &mut WireReader<'_>,
    document: DocumentId,
) -> Result<BrowserMessage, ProtocolError> {
    PointerLockResponse {
        document,
        request_id: reader.u64()?,
        disposition: reader.u8().and_then(decode_pointer_lock_disposition)?,
    }
    .validate()
    .map(BrowserMessage::PointerLockResponse)
}

pub(super) fn encode_renderer_input(
    message: &RendererMessage,
) -> Result<(u16, Vec<u8>), ProtocolError> {
    let mut writer = WireWriter::new();
    let kind = match message {
        RendererMessage::FullscreenRequest(request) => {
            let request = request.validate()?;
            writer.u64(request.document.get());
            writer.u64(request.request_id);
            writer.u8(match request.action {
                FullscreenAction::Enter => 1,
                FullscreenAction::Exit => 2,
            });
            0x0150
        }
        RendererMessage::PointerLockRequest(request) => {
            let request = request.validate()?;
            writer.u64(request.document.get());
            writer.u64(request.request_id);
            encode_target(&mut writer, request.target);
            0x0152
        }
        RendererMessage::TextSelectionUpdate(update) => {
            encode_selection_update(&mut writer, update)?;
            0x0156
        }
        _ => return Err(ProtocolError::InvalidPayload("renderer input message")),
    };
    Ok((kind, writer.finish()))
}

fn encode_selection_update(
    writer: &mut WireWriter,
    update: &TextSelectionUpdate,
) -> Result<(), ProtocolError> {
    update.validate()?;
    writer.u64(update.document.get());
    writer.u128(update.target.get());
    writer.u32(update.selection_start);
    writer.u32(update.selection_end);
    writer.u8(selection_direction_tag(update.direction));
    writer.u64(update.observed_input_sequence);
    writer.string(&update.value)
}

pub(super) fn decode_renderer_input(
    kind: u16,
    payload: &[u8],
) -> Result<RendererMessage, ProtocolError> {
    let mut reader = WireReader::new(payload);
    let document = reader.document()?;
    let message = match kind {
        0x0150 => decode_fullscreen_request(&mut reader, document),
        0x0152 => decode_pointer_lock_request(&mut reader, document),
        0x0156 => {
            decode_selection_update(&mut reader, document).map(RendererMessage::TextSelectionUpdate)
        }
        _ => Err(ProtocolError::UnexpectedMessage(kind)),
    }?;
    reader.finish()?;
    Ok(message)
}

fn decode_fullscreen_request(
    reader: &mut WireReader<'_>,
    document: DocumentId,
) -> Result<RendererMessage, ProtocolError> {
    FullscreenRequest {
        document,
        request_id: reader.u64()?,
        action: reader.u8().and_then(decode_fullscreen_action)?,
    }
    .validate()
    .map(RendererMessage::FullscreenRequest)
}

fn decode_pointer_lock_request(
    reader: &mut WireReader<'_>,
    document: DocumentId,
) -> Result<RendererMessage, ProtocolError> {
    PointerLockRequest {
        document,
        request_id: reader.u64()?,
        target: decode_target(reader)?,
    }
    .validate()
    .map(RendererMessage::PointerLockRequest)
}

fn decode_selection_update(
    reader: &mut WireReader<'_>,
    document: DocumentId,
) -> Result<TextSelectionUpdate, ProtocolError> {
    let update = TextSelectionUpdate {
        document,
        target: reader.u128().and_then(DocumentNodeId::new)?,
        selection_start: reader.u32()?,
        selection_end: reader.u32()?,
        direction: reader.u8().and_then(decode_selection_direction)?,
        observed_input_sequence: reader.u64()?,
        value: reader.string(MAX_RENDERER_TEXT_INPUT_BYTES)?,
    };
    update.validate()?;
    Ok(update)
}

#[cfg(test)]
#[path = "input/selection_tests.rs"]
mod selection_tests;

fn fullscreen_disposition_tag(disposition: FullscreenDisposition) -> u8 {
    match disposition {
        FullscreenDisposition::Entered => 1,
        FullscreenDisposition::Exited => 2,
        FullscreenDisposition::Denied => 3,
    }
}

fn decode_fullscreen_disposition(tag: u8) -> Result<FullscreenDisposition, ProtocolError> {
    match tag {
        1 => Ok(FullscreenDisposition::Entered),
        2 => Ok(FullscreenDisposition::Exited),
        3 => Ok(FullscreenDisposition::Denied),
        _ => Err(ProtocolError::InvalidPayload("fullscreen disposition")),
    }
}

fn pointer_lock_disposition_tag(disposition: PointerLockDisposition) -> u8 {
    match disposition {
        PointerLockDisposition::Entered => 1,
        PointerLockDisposition::Exited => 2,
        PointerLockDisposition::Denied => 3,
    }
}

fn decode_pointer_lock_disposition(tag: u8) -> Result<PointerLockDisposition, ProtocolError> {
    match tag {
        1 => Ok(PointerLockDisposition::Entered),
        2 => Ok(PointerLockDisposition::Exited),
        3 => Ok(PointerLockDisposition::Denied),
        _ => Err(ProtocolError::InvalidPayload("pointer lock disposition")),
    }
}

fn decode_fullscreen_action(tag: u8) -> Result<FullscreenAction, ProtocolError> {
    match tag {
        1 => Ok(FullscreenAction::Enter),
        2 => Ok(FullscreenAction::Exit),
        _ => Err(ProtocolError::InvalidPayload("fullscreen action")),
    }
}

fn encode_target(writer: &mut WireWriter, target: Option<DocumentNodeId>) {
    writer.bool(target.is_some());
    if let Some(target) = target {
        writer.u128(target.get());
    }
}

fn decode_target(reader: &mut WireReader<'_>) -> Result<Option<DocumentNodeId>, ProtocolError> {
    reader
        .bool()?
        .then(|| reader.u128().and_then(DocumentNodeId::new))
        .transpose()
}
