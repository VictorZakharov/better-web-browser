//! Messages about a document's requests, presentations and state, sent by the renderer.

use super::*;

pub(in super::super) fn encode_renderer_document(
    message: &RendererMessage,
) -> Result<(u16, Vec<u8>), ProtocolError> {
    let mut writer = WireWriter::new();
    let kind = match message {
        RendererMessage::FetchBatchStart { .. }
        | RendererMessage::FetchRequestStart { .. }
        | RendererMessage::FetchRequestChunk(_)
        | RendererMessage::FetchRequestEnd(_)
        | RendererMessage::FetchRequestAbort { .. }
        | RendererMessage::FetchResponseConsumed { .. } => encode_fetch(&mut writer, message)?,
        RendererMessage::PresentationStart { .. }
        | RendererMessage::PresentationChunk(_)
        | RendererMessage::PresentationEnd { .. } => encode_presentation(&mut writer, message)?,
        _ => encode_state(&mut writer, message)?,
    };
    Ok((kind, writer.finish()))
}

fn encode_fetch(writer: &mut WireWriter, message: &RendererMessage) -> Result<u16, ProtocolError> {
    Ok(match message {
        RendererMessage::FetchBatchStart {
            document,
            batch_id,
            request_count,
        } => {
            writer.u64(document.get());
            writer.u64(*batch_id);
            writer.u32(*request_count);
            0x0102
        }
        RendererMessage::FetchRequestStart { batch_id, request } => {
            writer.u64(*batch_id);
            encode_request_head(writer, request)?;
            0x0104
        }
        RendererMessage::FetchRequestChunk(chunk) => {
            encode_chunk(writer, chunk)?;
            0x0106
        }
        RendererMessage::FetchRequestEnd(request_id) => {
            writer.u64(*request_id);
            0x0108
        }
        RendererMessage::FetchRequestAbort {
            document,
            request_id,
        } => {
            writer.u64(document.get());
            writer.u64(*request_id);
            0x010a
        }
        RendererMessage::FetchResponseConsumed {
            document,
            request_id,
            total,
        } => {
            writer.u64(document.get());
            writer.u64(*request_id);
            writer.u32(*total);
            0x010c
        }
        _ => return Err(ProtocolError::InvalidPayload("renderer document message")),
    })
}

fn encode_presentation(
    writer: &mut WireWriter,
    message: &RendererMessage,
) -> Result<u16, ProtocolError> {
    Ok(match message {
        RendererMessage::PresentationStart {
            document,
            revision,
            total_length,
            encode_micros,
        } => {
            writer.u64(document.get());
            writer.u64(*revision);
            writer.u32(*total_length);
            writer.u64(*encode_micros);
            0x0112
        }
        RendererMessage::PresentationChunk(chunk) => {
            encode_chunk(writer, chunk)?;
            0x0114
        }
        RendererMessage::PresentationEnd { document, revision } => {
            writer.u64(document.get());
            writer.u64(*revision);
            0x0116
        }
        _ => return Err(ProtocolError::InvalidPayload("renderer document message")),
    })
}

/// Document progress, failures and what the page asks of its tab.
fn encode_state(writer: &mut WireWriter, message: &RendererMessage) -> Result<u16, ProtocolError> {
    Ok(match message {
        RendererMessage::RuntimeUpdate(update) => {
            encode_runtime_update(writer, update)?;
            0x0120
        }
        RendererMessage::DocumentFailed { document, detail } => {
            writer.u64(document.get());
            writer.string(detail)?;
            0x0118
        }
        RendererMessage::NavigationRequested {
            document,
            url,
            disposition,
            cause,
        } => {
            writer.u64(document.get());
            writer.string(url)?;
            writer.u8(disposition_tag(*disposition));
            writer.u8(cause_tag(*cause));
            0x011a
        }
        RendererMessage::PointerCursor(result) => {
            encode_pointer_cursor(writer, *result)?;
            0x011e
        }
        RendererMessage::ScrollCompleted { document, sequence } => {
            if *sequence == 0 {
                return Err(ProtocolError::InvalidPayload("scroll completion sequence"));
            }
            writer.u64(document.get());
            writer.u64(*sequence);
            0x0122
        }
        _ => return Err(ProtocolError::InvalidPayload("renderer document message")),
    })
}

fn encode_runtime_update(
    writer: &mut WireWriter,
    update: &RendererRuntimeUpdate,
) -> Result<(), ProtocolError> {
    writer.u64(update.document.get());
    writer.bool(update.clock_advanced);
    encode_runtime(writer, &update.runtime)?;
    encode_load(writer, update.load);
    writer.bool(update.next_timer_micros.is_some());
    if let Some(delay) = update.next_timer_micros {
        writer.u64(delay);
    }
    Ok(())
}

fn encode_pointer_cursor(
    writer: &mut WireWriter,
    result: PointerCursorResult,
) -> Result<(), ProtocolError> {
    let result = result.validate()?;
    writer.u64(result.document.get());
    writer.u64(result.sequence);
    writer.u8(match result.cursor {
        PointerCursor::Default => 1,
        PointerCursor::Pointer => 2,
    });
    Ok(())
}

fn disposition_tag(disposition: NavigationDisposition) -> u8 {
    match disposition {
        NavigationDisposition::CurrentTab => 1,
        NavigationDisposition::NewForegroundTab => 2,
        NavigationDisposition::NewBackgroundTab => 3,
    }
}

fn cause_tag(cause: NavigationCause) -> u8 {
    match cause {
        NavigationCause::UserActivation => 1,
        NavigationCause::Redirect => 2,
    }
}

pub(in super::super) fn decode_renderer_document(
    kind: u16,
    payload: &[u8],
) -> Result<RendererMessage, ProtocolError> {
    let mut reader = WireReader::new(payload);
    let message = match kind {
        0x0102 | 0x0104 | 0x0106 | 0x0108 | 0x010a | 0x010c => decode_fetch(kind, &mut reader)?,
        0x0112 | 0x0114 | 0x0116 => decode_presentation(kind, &mut reader)?,
        _ => decode_state(kind, &mut reader)?,
    };
    reader.finish()?;
    Ok(message)
}

fn decode_fetch(kind: u16, reader: &mut WireReader<'_>) -> Result<RendererMessage, ProtocolError> {
    match kind {
        0x0102 => decode_batch_start(reader),
        0x0104 => Ok(RendererMessage::FetchRequestStart {
            batch_id: reader.nonzero("Fetch batch")?,
            request: decode_request_head(reader)?,
        }),
        0x0106 => decode_chunk(reader).map(RendererMessage::FetchRequestChunk),
        0x0108 => reader
            .nonzero("Fetch request")
            .map(RendererMessage::FetchRequestEnd),
        0x010c => decode_consumption(reader),
        0x010a => decode_request_abort(reader),
        _ => Err(ProtocolError::UnexpectedMessage(kind)),
    }
}

fn decode_batch_start(reader: &mut WireReader<'_>) -> Result<RendererMessage, ProtocolError> {
    Ok(RendererMessage::FetchBatchStart {
        document: reader.document()?,
        batch_id: reader.nonzero("Fetch batch")?,
        request_count: reader.u32()?,
    })
}

fn decode_request_abort(reader: &mut WireReader<'_>) -> Result<RendererMessage, ProtocolError> {
    Ok(RendererMessage::FetchRequestAbort {
        document: reader.document()?,
        request_id: reader.nonzero("Fetch request")?,
    })
}

fn decode_consumption(reader: &mut WireReader<'_>) -> Result<RendererMessage, ProtocolError> {
    Ok(RendererMessage::FetchResponseConsumed {
        document: reader.document()?,
        request_id: reader.nonzero("Fetch consumption")?,
        total: reader.u32()?,
    })
}

fn decode_presentation(
    kind: u16,
    reader: &mut WireReader<'_>,
) -> Result<RendererMessage, ProtocolError> {
    match kind {
        0x0112 => decode_presentation_start(reader),
        0x0114 => decode_chunk(reader).map(RendererMessage::PresentationChunk),
        0x0116 => Ok(RendererMessage::PresentationEnd {
            document: reader.document()?,
            revision: reader.nonzero("presentation revision")?,
        }),
        _ => Err(ProtocolError::UnexpectedMessage(kind)),
    }
}

fn decode_presentation_start(
    reader: &mut WireReader<'_>,
) -> Result<RendererMessage, ProtocolError> {
    Ok(RendererMessage::PresentationStart {
        document: reader.document()?,
        revision: reader.nonzero("presentation revision")?,
        total_length: reader.u32()?,
        encode_micros: reader.u64()?,
    })
}

fn decode_state(kind: u16, reader: &mut WireReader<'_>) -> Result<RendererMessage, ProtocolError> {
    match kind {
        0x0120 => decode_runtime_update(reader),
        0x0118 => Ok(RendererMessage::DocumentFailed {
            document: reader.document()?,
            detail: reader.string(MAX_CONTROL_PAYLOAD)?,
        }),
        0x011a => decode_navigation_request(reader),
        0x011e => decode_pointer_cursor(reader),
        0x0122 => decode_scroll_completion(reader),
        _ => Err(ProtocolError::UnexpectedMessage(kind)),
    }
}

fn decode_runtime_update(reader: &mut WireReader<'_>) -> Result<RendererMessage, ProtocolError> {
    Ok(RendererMessage::RuntimeUpdate(Box::new(
        RendererRuntimeUpdate {
            document: reader.document()?,
            clock_advanced: reader.bool()?,
            runtime: decode_runtime(reader)?,
            load: decode_load(reader)?,
            next_timer_micros: reader.optional(WireReader::u64)?,
        },
    )))
}

fn decode_navigation_request(
    reader: &mut WireReader<'_>,
) -> Result<RendererMessage, ProtocolError> {
    Ok(RendererMessage::NavigationRequested {
        document: reader.document()?,
        url: reader.string(MAX_URL_BYTES)?,
        disposition: reader.u8().and_then(decode_disposition)?,
        cause: reader.u8().and_then(decode_cause)?,
    })
}

fn decode_disposition(tag: u8) -> Result<NavigationDisposition, ProtocolError> {
    match tag {
        1 => Ok(NavigationDisposition::CurrentTab),
        2 => Ok(NavigationDisposition::NewForegroundTab),
        3 => Ok(NavigationDisposition::NewBackgroundTab),
        _ => Err(ProtocolError::InvalidPayload("navigation disposition")),
    }
}

fn decode_cause(tag: u8) -> Result<NavigationCause, ProtocolError> {
    match tag {
        1 => Ok(NavigationCause::UserActivation),
        2 => Ok(NavigationCause::Redirect),
        _ => Err(ProtocolError::InvalidPayload("navigation cause")),
    }
}

fn decode_pointer_cursor(reader: &mut WireReader<'_>) -> Result<RendererMessage, ProtocolError> {
    PointerCursorResult {
        document: reader.document()?,
        sequence: reader.u64()?,
        cursor: match reader.u8()? {
            1 => PointerCursor::Default,
            2 => PointerCursor::Pointer,
            _ => return Err(ProtocolError::InvalidPayload("pointer cursor")),
        },
    }
    .validate()
    .map(RendererMessage::PointerCursor)
}

fn decode_scroll_completion(reader: &mut WireReader<'_>) -> Result<RendererMessage, ProtocolError> {
    let document = reader.document()?;
    let sequence = reader.u64()?;
    if sequence == 0 {
        return Err(ProtocolError::InvalidPayload("scroll completion sequence"));
    }
    Ok(RendererMessage::ScrollCompleted { document, sequence })
}
