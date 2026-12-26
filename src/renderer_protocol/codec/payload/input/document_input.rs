//! One native input event of a document. The message kind names the event.

use super::tags::*;
use super::{decode_target, encode_target, text};
use crate::limits::{MAX_HISTORY_STATE_BYTES, MAX_URL_BYTES};
use crate::renderer_protocol::input::*;
use crate::renderer_protocol::wire::{WireReader, WireWriter};
use crate::renderer_protocol::{DocumentId, ProtocolError, ScrollRestorationMode};

pub(super) fn encode(writer: &mut WireWriter, input: &DocumentInput) -> Result<u16, ProtocolError> {
    input.validate()?;
    writer.u64(input.document().get());
    writer.u64(input.sequence());
    encode_event(writer, input)
}

/// Writes the fields after the document and sequence, and returns the message kind.
fn encode_event(writer: &mut WireWriter, input: &DocumentInput) -> Result<u16, ProtocolError> {
    match input {
        DocumentInput::Wheel(input) => Ok(encode_wheel(writer, input)),
        DocumentInput::Pointer(input) => Ok(encode_pointer(writer, input)),
        DocumentInput::Keyboard(input) => encode_keyboard(writer, input),
        DocumentInput::Text(input) => text::encode(writer, input).map(|()| 0x0145),
        DocumentInput::NativeText(input) => encode_native_text(writer, input),
        DocumentInput::Selection(input) => Ok(encode_selection(writer, input)),
        DocumentInput::Focus(input) => Ok(encode_focus(writer, input)),
        DocumentInput::Scroll(input) => Ok(encode_scroll(writer, input)),
        DocumentInput::Lifecycle(input) => Ok(encode_lifecycle(writer, input)),
        DocumentInput::History(input) => encode_history(writer, input),
    }
}

fn encode_wheel(writer: &mut WireWriter, input: &WheelInput) -> u16 {
    writer.f32(input.x);
    writer.f32(input.y);
    writer.f32(input.delta_x);
    writer.f32(input.delta_y);
    writer.f32(input.viewport_y);
    encode_modifiers(writer, input.modifiers);
    encode_target(writer, input.target);
    0x0151
}

fn encode_pointer(writer: &mut WireWriter, input: &PointerInput) -> u16 {
    writer.u8(pointer_phase_tag(input.phase));
    writer.u8(pointer_button_tag(input.button));
    writer.u8(input.buttons);
    writer.f32(input.x);
    writer.f32(input.y);
    encode_modifiers(writer, input.modifiers);
    encode_target(writer, input.target);
    0x0141
}

fn encode_keyboard(writer: &mut WireWriter, input: &KeyboardInput) -> Result<u16, ProtocolError> {
    writer.u8(key_phase_tag(input.phase));
    writer.string(&input.key)?;
    writer.string(&input.code)?;
    writer.bool(input.repeat);
    encode_modifiers(writer, input.modifiers);
    encode_target(writer, input.target);
    Ok(0x0143)
}

fn encode_native_text(
    writer: &mut WireWriter,
    input: &NativeTextInput,
) -> Result<u16, ProtocolError> {
    text::encode(writer, &input.text)?;
    writer.u32(input.generation);
    writer.u8(input.intent.tag());
    writer.bool(input.pre_selection.is_some());
    if let Some((start, end)) = input.pre_selection {
        writer.u32(start);
        writer.u32(end);
    }
    Ok(0x0157)
}

fn encode_selection(writer: &mut WireWriter, input: &TextSelectionInput) -> u16 {
    writer.u128(input.target.get());
    writer.u32(input.selection_start);
    writer.u32(input.selection_end);
    writer.u8(selection_direction_tag(input.direction));
    0x0159
}

fn encode_focus(writer: &mut WireWriter, input: &FocusInput) -> u16 {
    writer.bool(input.focused);
    encode_target(writer, input.target);
    0x0147
}

fn encode_scroll(writer: &mut WireWriter, input: &ScrollInput) -> u16 {
    writer.f32(input.x);
    writer.f32(input.y);
    0x0149
}

fn encode_lifecycle(writer: &mut WireWriter, input: &LifecycleInput) -> u16 {
    writer.u8(lifecycle_tag(input.state));
    0x014b
}

fn encode_history(
    writer: &mut WireWriter,
    input: &HistoryTraversalInput,
) -> Result<u16, ProtocolError> {
    writer.string(&input.url)?;
    writer.bool(input.state.is_some());
    if let Some(state) = &input.state {
        writer.string(state)?;
    }
    writer.u32(input.history_length);
    writer.u32(input.history_index);
    writer.u8(input.scroll_restoration.wire_tag());
    writer.bool(input.scroll_y.is_some());
    if let Some(scroll_y) = input.scroll_y {
        writer.f32(scroll_y);
    }
    Ok(0x0155)
}

pub(super) fn decode(
    kind: u16,
    reader: &mut WireReader<'_>,
    document: DocumentId,
) -> Result<DocumentInput, ProtocolError> {
    let sequence = reader.u64()?;
    let input = decode_event(kind, reader, document, sequence)?;
    input.validate()?;
    Ok(input)
}

fn decode_event(
    kind: u16,
    reader: &mut WireReader<'_>,
    document: DocumentId,
    sequence: u64,
) -> Result<DocumentInput, ProtocolError> {
    match kind {
        0x0151 => decode_wheel(reader, document, sequence),
        0x0141 => decode_pointer(reader, document, sequence),
        0x0143 => decode_keyboard(reader, document, sequence),
        0x0145 => text::decode(reader, document, sequence).map(DocumentInput::Text),
        0x0157 => decode_native_text(reader, document, sequence),
        0x0159 => decode_selection(reader, document, sequence),
        0x0147 | 0x0149 | 0x014b => decode_state(kind, reader, document, sequence),
        0x0155 => decode_history(reader, document, sequence),
        _ => Err(ProtocolError::UnexpectedMessage(kind)),
    }
}

fn decode_wheel(
    reader: &mut WireReader<'_>,
    document: DocumentId,
    sequence: u64,
) -> Result<DocumentInput, ProtocolError> {
    let [x, y, delta_x, delta_y, viewport_y] = reader.array(WireReader::f32)?;
    Ok(DocumentInput::Wheel(WheelInput {
        document,
        sequence,
        x,
        y,
        delta_x,
        delta_y,
        viewport_y,
        modifiers: decode_modifiers(reader)?,
        target: decode_target(reader)?,
    }))
}

fn decode_pointer(
    reader: &mut WireReader<'_>,
    document: DocumentId,
    sequence: u64,
) -> Result<DocumentInput, ProtocolError> {
    Ok(DocumentInput::Pointer(PointerInput {
        document,
        sequence,
        phase: reader.u8().and_then(decode_pointer_phase)?,
        button: reader.u8().and_then(decode_pointer_button)?,
        buttons: reader.u8()?,
        x: reader.f32()?,
        y: reader.f32()?,
        modifiers: decode_modifiers(reader)?,
        target: decode_target(reader)?,
    }))
}

fn decode_keyboard(
    reader: &mut WireReader<'_>,
    document: DocumentId,
    sequence: u64,
) -> Result<DocumentInput, ProtocolError> {
    Ok(DocumentInput::Keyboard(KeyboardInput {
        document,
        sequence,
        phase: reader.u8().and_then(decode_key_phase)?,
        key: reader.string(64)?,
        code: reader.string(64)?,
        repeat: reader.bool()?,
        modifiers: decode_modifiers(reader)?,
        target: decode_target(reader)?,
    }))
}

fn decode_native_text(
    reader: &mut WireReader<'_>,
    document: DocumentId,
    sequence: u64,
) -> Result<DocumentInput, ProtocolError> {
    Ok(DocumentInput::NativeText(NativeTextInput {
        text: text::decode(reader, document, sequence)?,
        generation: reader.u32()?,
        intent: reader.u8().and_then(TextEditIntent::from_tag)?,
        pre_selection: reader.optional(|reader| Ok((reader.u32()?, reader.u32()?)))?,
    }))
}

fn decode_selection(
    reader: &mut WireReader<'_>,
    document: DocumentId,
    sequence: u64,
) -> Result<DocumentInput, ProtocolError> {
    Ok(DocumentInput::Selection(TextSelectionInput {
        document,
        sequence,
        target: reader.u128().and_then(DocumentNodeId::new)?,
        selection_start: reader.u32()?,
        selection_end: reader.u32()?,
        direction: reader.u8().and_then(decode_selection_direction)?,
    }))
}

/// Focus, scroll position and lifecycle changes.
fn decode_state(
    kind: u16,
    reader: &mut WireReader<'_>,
    document: DocumentId,
    sequence: u64,
) -> Result<DocumentInput, ProtocolError> {
    Ok(match kind {
        0x0147 => DocumentInput::Focus(FocusInput {
            document,
            sequence,
            focused: reader.bool()?,
            target: decode_target(reader)?,
        }),
        0x0149 => DocumentInput::Scroll(ScrollInput {
            document,
            sequence,
            x: reader.f32()?,
            y: reader.f32()?,
        }),
        0x014b => DocumentInput::Lifecycle(LifecycleInput {
            document,
            sequence,
            state: reader.u8().and_then(decode_lifecycle)?,
        }),
        _ => return Err(ProtocolError::UnexpectedMessage(kind)),
    })
}

fn decode_history(
    reader: &mut WireReader<'_>,
    document: DocumentId,
    sequence: u64,
) -> Result<DocumentInput, ProtocolError> {
    Ok(DocumentInput::History(HistoryTraversalInput {
        document,
        sequence,
        url: reader.string(MAX_URL_BYTES)?,
        state: reader.optional(|reader| reader.string(MAX_HISTORY_STATE_BYTES))?,
        history_length: reader.u32()?,
        history_index: reader.u32()?,
        scroll_restoration: reader.u8().and_then(ScrollRestorationMode::from_wire_tag)?,
        scroll_y: reader.optional(WireReader::f32)?,
    }))
}

fn encode_modifiers(writer: &mut WireWriter, modifiers: InputModifiers) {
    writer.bool(modifiers.alt);
    writer.bool(modifiers.control);
    writer.bool(modifiers.shift);
    writer.bool(modifiers.meta);
}

fn decode_modifiers(reader: &mut WireReader<'_>) -> Result<InputModifiers, ProtocolError> {
    Ok(InputModifiers {
        alt: reader.bool()?,
        control: reader.bool()?,
        shift: reader.bool()?,
        meta: reader.bool()?,
    })
}
