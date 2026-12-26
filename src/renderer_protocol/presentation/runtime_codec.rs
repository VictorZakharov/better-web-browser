//! Bounded serialization of document runtime updates, independent of presentation pixels.
use super::super::wire::{WireReader, WireWriter};
use super::{NativeTextRejection, ProtocolError, RuntimeReport, WheelAcknowledgement, wheel};
use crate::limits::{
    MAX_RENDERER_TEXT_INPUT_BYTES, MAX_RUNTIME_REPORT_ENTRIES, MAX_RUNTIME_REPORT_TEXT_BYTES,
};
use crate::renderer_protocol::DocumentNodeId;

mod media;
mod navigation;

pub(in crate::renderer_protocol) fn encode_runtime(
    writer: &mut WireWriter,
    report: &RuntimeReport,
) -> Result<(), ProtocolError> {
    writer.u64(report.scripts_executed);
    writer.u64(report.dom_mutations);
    encode_strings(writer, &report.errors, "runtime errors count")?;
    encode_strings(writer, &report.console, "runtime console count")?;
    encode_strings(writer, &report.diagnostics, "runtime diagnostics count")?;
    navigation::encode_request(writer, report)?;
    encode_scrolling(writer, report)?;
    navigation::encode_history(writer, report)?;
    encode_text_rejection(writer, report.native_text_rejection.as_ref())?;
    encode_strings(
        writer,
        &report.cookie_updates,
        "runtime cookie updates count",
    )?;
    writer.bool(report.runtime_active);
    writer.bool(report.runtime_stopped);
    writer.bool(report.render_requested);
    media::encode(writer, report.media.as_ref())
}

fn encode_scrolling(writer: &mut WireWriter, report: &RuntimeReport) -> Result<(), ProtocolError> {
    writer.bool(report.viewport_scroll_y.is_some());
    if let Some(y) = report.viewport_scroll_y {
        writer.f32(valid_scroll_offset(y, "viewport scroll offset")?);
    }
    if !report.viewport_wheel_delta_y.is_finite() {
        return Err(ProtocolError::InvalidPayload("viewport wheel delta"));
    }
    writer.f32(report.viewport_wheel_delta_y);
    wheel::encode(writer, &report.wheel_acknowledgements)?;
    writer.optional(report.wheel_has_blocking_listeners, WireWriter::bool);
    writer.optional(report.wheel_has_nested_scroll, WireWriter::bool);
    Ok(())
}

fn encode_text_rejection(
    writer: &mut WireWriter,
    rejection: Option<&NativeTextRejection>,
) -> Result<(), ProtocolError> {
    writer.bool(rejection.is_some());
    let Some(rejection) = rejection else {
        return Ok(());
    };
    if rejection.value.len() > MAX_RENDERER_TEXT_INPUT_BYTES {
        return Err(ProtocolError::InvalidPayload("native text rejection"));
    }
    validate_text_rejection(rejection)?;
    writer.u64(rejection.sequence);
    writer.u32(rejection.generation);
    writer.u128(rejection.target.get());
    writer.string(&rejection.value)?;
    writer.u32(rejection.selection_start);
    writer.u32(rejection.selection_end);
    Ok(())
}

fn validate_text_rejection(rejection: &NativeTextRejection) -> Result<(), ProtocolError> {
    if rejection.sequence == 0
        || rejection.selection_start > rejection.selection_end
        || rejection.selection_end as usize > rejection.value.encode_utf16().count()
    {
        return Err(ProtocolError::InvalidPayload("native text rejection"));
    }
    Ok(())
}

fn valid_scroll_offset(offset: f32, field: &'static str) -> Result<f32, ProtocolError> {
    if !offset.is_finite() || offset < 0.0 {
        return Err(ProtocolError::InvalidPayload(field));
    }
    Ok(offset)
}

pub(in crate::renderer_protocol) fn decode_runtime(
    reader: &mut WireReader<'_>,
) -> Result<RuntimeReport, ProtocolError> {
    let [scripts_executed, dom_mutations] = reader.array(WireReader::u64)?;
    let [errors, console, diagnostics] = reader.array(decode_strings)?;
    let (navigation_url, navigation_options) = navigation::decode_request(reader)?;
    let scrolling = decode_scrolling(reader)?;
    let (history_actions, history_traversal_ack) = navigation::decode_history(reader)?;
    let native_text_rejection = reader.optional(decode_text_rejection)?;
    let cookie_updates = decode_strings(reader)?;
    let [runtime_active, runtime_stopped, render_requested] = reader.array(WireReader::bool)?;
    Ok(RuntimeReport {
        scripts_executed,
        dom_mutations,
        errors,
        console,
        diagnostics,
        navigation_url,
        navigation_options,
        viewport_scroll_y: scrolling.offset_y,
        viewport_wheel_delta_y: scrolling.wheel_delta_y,
        wheel_acknowledgements: scrolling.acknowledgements,
        wheel_has_blocking_listeners: scrolling.has_blocking_listeners,
        wheel_has_nested_scroll: scrolling.has_nested_scroll,
        history_actions,
        history_traversal_ack,
        native_text_rejection,
        cookie_updates,
        runtime_active,
        runtime_stopped,
        render_requested,
        media: reader.optional(media::decode)?,
    })
}

/// The viewport and wheel part of a runtime report.
struct Scrolling {
    offset_y: Option<f32>,
    wheel_delta_y: f32,
    acknowledgements: Vec<WheelAcknowledgement>,
    has_blocking_listeners: Option<bool>,
    has_nested_scroll: Option<bool>,
}

fn decode_scrolling(reader: &mut WireReader<'_>) -> Result<Scrolling, ProtocolError> {
    let offset_y = reader.optional(|reader| {
        reader
            .f32()
            .and_then(|y| valid_scroll_offset(y, "viewport scroll offset"))
    })?;
    let wheel_delta_y = reader.f32()?;
    if !wheel_delta_y.is_finite() {
        return Err(ProtocolError::InvalidPayload("viewport wheel delta"));
    }
    Ok(Scrolling {
        offset_y,
        wheel_delta_y,
        acknowledgements: wheel::decode(reader)?,
        has_blocking_listeners: reader.optional(WireReader::bool)?,
        has_nested_scroll: reader.optional(WireReader::bool)?,
    })
}

fn decode_text_rejection(
    reader: &mut WireReader<'_>,
) -> Result<NativeTextRejection, ProtocolError> {
    let rejection = NativeTextRejection {
        sequence: reader.u64()?,
        generation: reader.u32()?,
        target: reader.u128().and_then(DocumentNodeId::new)?,
        value: reader.string(MAX_RENDERER_TEXT_INPUT_BYTES)?,
        selection_start: reader.u32()?,
        selection_end: reader.u32()?,
    };
    validate_text_rejection(&rejection)?;
    Ok(rejection)
}

fn encode_strings(
    writer: &mut WireWriter,
    values: &[String],
    field: &'static str,
) -> Result<(), ProtocolError> {
    if values.len() > MAX_RUNTIME_REPORT_ENTRIES {
        return Err(ProtocolError::InvalidPayload(field));
    }
    writer.u32(values.len() as u32);
    for value in values {
        if value.len() > MAX_RUNTIME_REPORT_TEXT_BYTES {
            return Err(ProtocolError::InvalidPayload("runtime report text"));
        }
        writer.string(value)?;
    }
    Ok(())
}

fn decode_strings(reader: &mut WireReader<'_>) -> Result<Vec<String>, ProtocolError> {
    let count = reader.count(MAX_RUNTIME_REPORT_ENTRIES, "runtime report count")?;
    (0..count)
        .map(|_| reader.string(MAX_RUNTIME_REPORT_TEXT_BYTES))
        .collect()
}
