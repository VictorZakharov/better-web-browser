//! Shared document fields and bounded transfer chunks.
use super::*;
use crate::limits::{
    MAX_HISTORY_STATE_BYTES, MAX_PAGE_DIAGNOSTIC_SELECTOR_BYTES, MAX_PAGE_DIAGNOSTIC_SELECTORS,
};
use crate::renderer_protocol::document::MAX_SERVICE_WORKER_CONTROLLER_BYTES;
use crate::renderer_protocol::{DocumentId, NotificationPermission, ScrollRestorationMode};

pub(super) fn encode_document_start(
    writer: &mut WireWriter,
    start: &DocumentStart,
) -> Result<(), ProtocolError> {
    start.validate()?;
    writer.u64(start.document.get());
    writer.string(&start.url)?;
    writer.u16(start.status);
    writer.string(&start.content_type)?;
    encode_strings(writer, &start.csp_policies)?;
    encode_strings(writer, &start.diagnostic_selectors)?;
    writer.u32(start.body_length);
    writer.u32(start.history_length);
    writer.u32(start.history_index);
    writer.bool(start.history_state.is_some());
    if let Some(state) = &start.history_state {
        writer.string(state)?;
    }
    writer.u8(start.scroll_restoration.wire_tag());
    encode_viewport(writer, start.viewport);
    writer.bool(start.prefers_dark_color_scheme);
    writer.u8(notification_permission_tag(start.notification_permission));
    writer.string(&start.service_worker_controller)
}

pub(super) fn decode_document_start(
    reader: &mut WireReader<'_>,
) -> Result<DocumentStart, ProtocolError> {
    let (document, url, status, content_type) = decode_response_line(reader)?;
    let csp_policies = decode_strings(reader, 32, 16 * 1024, "document CSP")?;
    let diagnostic_selectors = decode_strings(
        reader,
        MAX_PAGE_DIAGNOSTIC_SELECTORS,
        MAX_PAGE_DIAGNOSTIC_SELECTOR_BYTES,
        "document diagnostic selectors",
    )?;
    let body_length = reader.u32()?;
    let history = decode_history_context(reader)?;
    let start = DocumentStart {
        document,
        url,
        status,
        content_type,
        csp_policies,
        diagnostic_selectors,
        body_length,
        history_length: history.length,
        history_index: history.index,
        history_state: history.state,
        scroll_restoration: history.scroll_restoration,
        viewport: decode_viewport(reader)?,
        prefers_dark_color_scheme: reader.bool()?,
        notification_permission: reader.u8().and_then(decode_notification_permission)?,
        service_worker_controller: reader.string(MAX_SERVICE_WORKER_CONTROLLER_BYTES)?,
    };
    start.validate().map(|()| start)
}

fn decode_response_line(
    reader: &mut WireReader<'_>,
) -> Result<(DocumentId, String, u16, String), ProtocolError> {
    Ok((
        reader.document()?,
        reader.string(MAX_URL_BYTES)?,
        reader.u16()?,
        reader.string(16 * 1024)?,
    ))
}

/// The document's place in its tab's session history.
struct HistoryContext {
    length: u32,
    index: u32,
    state: Option<String>,
    scroll_restoration: ScrollRestorationMode,
}

fn decode_history_context(reader: &mut WireReader<'_>) -> Result<HistoryContext, ProtocolError> {
    Ok(HistoryContext {
        length: reader.u32()?,
        index: reader.u32()?,
        state: reader.optional(|reader| reader.string(MAX_HISTORY_STATE_BYTES))?,
        scroll_restoration: reader.u8().and_then(ScrollRestorationMode::from_wire_tag)?,
    })
}

fn encode_strings(writer: &mut WireWriter, values: &[String]) -> Result<(), ProtocolError> {
    writer.u32(values.len() as u32);
    for value in values {
        writer.string(value)?;
    }
    Ok(())
}

fn decode_strings(
    reader: &mut WireReader<'_>,
    maximum_count: usize,
    maximum_bytes: usize,
    field: &'static str,
) -> Result<Vec<String>, ProtocolError> {
    let count = reader.count(maximum_count, field)?;
    (0..count).map(|_| reader.string(maximum_bytes)).collect()
}

fn notification_permission_tag(permission: NotificationPermission) -> u8 {
    match permission {
        NotificationPermission::Default => 0,
        NotificationPermission::Granted => 1,
        NotificationPermission::Denied => 2,
    }
}

fn decode_notification_permission(tag: u8) -> Result<NotificationPermission, ProtocolError> {
    match tag {
        0 => Ok(NotificationPermission::Default),
        1 => Ok(NotificationPermission::Granted),
        2 => Ok(NotificationPermission::Denied),
        _ => Err(ProtocolError::InvalidPayload("notification permission")),
    }
}

pub(super) fn encode_viewport(writer: &mut WireWriter, viewport: PresentedViewport) {
    writer.f32(viewport.width);
    writer.f32(viewport.overflow_width);
    writer.f32(viewport.height);
    writer.f32(viewport.style_width);
    writer.u32(viewport.dpi);
    writer.bool(viewport.prefers_dark_color_scheme);
    writer.u32(viewport.refresh_rate.numerator());
    writer.u32(viewport.refresh_rate.denominator());
}

pub(super) fn decode_viewport(
    reader: &mut WireReader<'_>,
) -> Result<PresentedViewport, ProtocolError> {
    PresentedViewport {
        width: reader.f32()?,
        overflow_width: reader.f32()?,
        height: reader.f32()?,
        style_width: reader.f32()?,
        dpi: reader.u32()?,
        prefers_dark_color_scheme: reader.bool()?,
        refresh_rate: crate::engine::rendering::RefreshRate::new(reader.u32()?, reader.u32()?)
            .ok_or(ProtocolError::InvalidPayload("display refresh rate"))?,
    }
    .validate()
}

pub(super) fn encode_chunk(
    writer: &mut WireWriter,
    chunk: &TransferChunk,
) -> Result<(), ProtocolError> {
    if chunk.transfer_id == 0 || chunk.bytes.len() > MAX_FRAME_PAYLOAD.saturating_sub(16) {
        return Err(ProtocolError::InvalidPayload("transfer chunk"));
    }
    writer.u64(chunk.transfer_id);
    writer.u32(chunk.offset);
    writer.bytes(&chunk.bytes)
}

pub(super) fn decode_chunk(reader: &mut WireReader<'_>) -> Result<TransferChunk, ProtocolError> {
    Ok(TransferChunk {
        transfer_id: reader.nonzero("transfer")?,
        offset: reader.u32()?,
        bytes: reader.bytes(MAX_FRAME_PAYLOAD.saturating_sub(16))?,
    })
}
