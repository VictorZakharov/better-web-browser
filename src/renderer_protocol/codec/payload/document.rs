mod fields;
mod renderer;
use super::fetch::{
    decode_error_kind, decode_request_head, decode_response_head, encode_request_head,
    encode_response_head, error_kind_tag,
};
use crate::limits::{MAX_CONTROL_PAYLOAD, MAX_FRAME_PAYLOAD, MAX_URL_BYTES};
use crate::renderer_protocol::document::*;
use crate::renderer_protocol::fetch::*;
use crate::renderer_protocol::presentation::codec::{
    decode_load, decode_runtime, encode_load, encode_runtime,
};
use crate::renderer_protocol::wire::{WireReader, WireWriter};
use crate::renderer_protocol::{
    BrowserMessage, DocumentId, NavigationCause, NavigationDisposition, PointerCursor,
    PointerCursorResult, ProtocolError, RendererMessage, RendererRuntimeUpdate,
};
use fields::*;
pub(super) use renderer::{decode_renderer_document, encode_renderer_document};

pub(super) fn encode_browser_document(
    message: &BrowserMessage,
) -> Result<(u16, Vec<u8>), ProtocolError> {
    let mut writer = WireWriter::new();
    let kind = match message {
        BrowserMessage::FetchResponseStart(_)
        | BrowserMessage::FetchResponseChunk(_)
        | BrowserMessage::FetchResponseEnd(_)
        | BrowserMessage::FetchResponseAbort(_) => encode_fetch_response(&mut writer, message)?,
        BrowserMessage::AdvanceTime { .. }
        | BrowserMessage::ViewportChanged { .. }
        | BrowserMessage::CancelDocument(_) => encode_document_control(&mut writer, message)?,
        _ => encode_navigation(&mut writer, message)?,
    };
    Ok((kind, writer.finish()))
}

fn encode_navigation(
    writer: &mut WireWriter,
    message: &BrowserMessage,
) -> Result<u16, ProtocolError> {
    Ok(match message {
        BrowserMessage::BeginStreamingDocument(start) => {
            encode_streaming_start(writer, start)?;
            0x0107
        }
        BrowserMessage::AbortDocument { document, message } => {
            encode_abort(writer, *document, message)?;
            0x0109
        }
        BrowserMessage::BeginDocument(start) => {
            encode_document_start(writer, start)?;
            0x0101
        }
        BrowserMessage::DocumentChunk(chunk) => {
            encode_chunk(writer, chunk)?;
            0x0103
        }
        BrowserMessage::EndDocument(document) => {
            writer.u64(document.get());
            0x0105
        }
        _ => return Err(ProtocolError::InvalidPayload("browser document message")),
    })
}

fn encode_abort(
    writer: &mut WireWriter,
    document: DocumentId,
    message: &str,
) -> Result<(), ProtocolError> {
    if message.len() > 16 * 1024 {
        return Err(ProtocolError::InvalidPayload("navigation error length"));
    }
    writer.u64(document.get());
    writer.string(message)
}

fn encode_streaming_start(
    writer: &mut WireWriter,
    start: &DocumentStart,
) -> Result<(), ProtocolError> {
    if start.body_length != 0 {
        return Err(ProtocolError::InvalidPayload("streaming document length"));
    }
    encode_document_start(writer, start)
}

fn encode_fetch_response(
    writer: &mut WireWriter,
    message: &BrowserMessage,
) -> Result<u16, ProtocolError> {
    Ok(match message {
        BrowserMessage::FetchResponseStart(head) => {
            encode_response_head(writer, head)?;
            0x0111
        }
        BrowserMessage::FetchResponseChunk(chunk) => {
            encode_chunk(writer, chunk)?;
            0x0113
        }
        BrowserMessage::FetchResponseEnd(end) => {
            writer.u64(end.request_id);
            writer.u32(end.total_length);
            0x0115
        }
        BrowserMessage::FetchResponseAbort(abort) => {
            writer.u64(abort.request_id);
            writer.u8(error_kind_tag(abort.error.kind));
            writer.string(&abort.error.message)?;
            0x0117
        }
        _ => return Err(ProtocolError::InvalidPayload("browser document message")),
    })
}

fn encode_document_control(
    writer: &mut WireWriter,
    message: &BrowserMessage,
) -> Result<u16, ProtocolError> {
    Ok(match message {
        BrowserMessage::AdvanceTime {
            document,
            elapsed_micros,
            max_callbacks,
        } => {
            writer.u64(document.get());
            writer.u64(*elapsed_micros);
            writer.u32(*max_callbacks);
            0x0121
        }
        BrowserMessage::ViewportChanged { document, viewport } => {
            writer.u64(document.get());
            encode_viewport(writer, *viewport);
            0x0123
        }
        BrowserMessage::CancelDocument(document) => {
            writer.u64(document.get());
            0x0125
        }
        _ => return Err(ProtocolError::InvalidPayload("browser document message")),
    })
}

pub(super) fn decode_browser_document(
    kind: u16,
    payload: &[u8],
) -> Result<BrowserMessage, ProtocolError> {
    let mut reader = WireReader::new(payload);
    let message = match kind {
        0x0101 | 0x0103 | 0x0105 | 0x0107 | 0x0109 => decode_navigation(kind, &mut reader)?,
        0x0111 | 0x0113 | 0x0115 | 0x0117 => decode_fetch_response(kind, &mut reader)?,
        _ => decode_document_control(kind, &mut reader)?,
    };
    reader.finish()?;
    Ok(message)
}

fn decode_navigation(
    kind: u16,
    reader: &mut WireReader<'_>,
) -> Result<BrowserMessage, ProtocolError> {
    match kind {
        0x0107 => decode_streaming_start(reader).map(BrowserMessage::BeginStreamingDocument),
        0x0109 => Ok(BrowserMessage::AbortDocument {
            document: reader.document()?,
            message: reader.string(16 * 1024)?,
        }),
        0x0101 => decode_document_start(reader).map(BrowserMessage::BeginDocument),
        0x0103 => decode_chunk(reader).map(BrowserMessage::DocumentChunk),
        0x0105 => reader.document().map(BrowserMessage::EndDocument),
        _ => Err(ProtocolError::UnexpectedMessage(kind)),
    }
}

fn decode_streaming_start(reader: &mut WireReader<'_>) -> Result<DocumentStart, ProtocolError> {
    let start = decode_document_start(reader)?;
    if start.body_length != 0 {
        return Err(ProtocolError::InvalidPayload("streaming document length"));
    }
    Ok(start)
}

fn decode_fetch_response(
    kind: u16,
    reader: &mut WireReader<'_>,
) -> Result<BrowserMessage, ProtocolError> {
    match kind {
        0x0111 => decode_response_head(reader).map(BrowserMessage::FetchResponseStart),
        0x0113 => decode_chunk(reader).map(BrowserMessage::FetchResponseChunk),
        0x0115 => Ok(BrowserMessage::FetchResponseEnd(FetchResponseEnd {
            request_id: reader.nonzero("Fetch response")?,
            total_length: reader.u32()?,
        })),
        0x0117 => decode_fetch_abort(reader),
        _ => Err(ProtocolError::UnexpectedMessage(kind)),
    }
}

fn decode_fetch_abort(reader: &mut WireReader<'_>) -> Result<BrowserMessage, ProtocolError> {
    Ok(BrowserMessage::FetchResponseAbort(FetchResponseAbort {
        request_id: reader.nonzero("Fetch response")?,
        error: BrowserFetchError {
            kind: reader.u8().and_then(decode_error_kind)?,
            message: reader.string(64 * 1024)?,
        },
    }))
}

fn decode_document_control(
    kind: u16,
    reader: &mut WireReader<'_>,
) -> Result<BrowserMessage, ProtocolError> {
    match kind {
        0x0121 => Ok(BrowserMessage::AdvanceTime {
            document: reader.document()?,
            elapsed_micros: reader.u64()?,
            max_callbacks: reader.u32()?,
        }),
        0x0123 => Ok(BrowserMessage::ViewportChanged {
            document: reader.document()?,
            viewport: decode_viewport(reader)?,
        }),
        0x0125 => reader.document().map(BrowserMessage::CancelDocument),
        _ => Err(ProtocolError::UnexpectedMessage(kind)),
    }
}
