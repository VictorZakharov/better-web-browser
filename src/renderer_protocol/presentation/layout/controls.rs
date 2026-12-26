use super::*;
use crate::engine::CheckableState;

pub(super) fn encode_control(
    writer: &mut WireWriter,
    spec: &ControlSpec,
) -> Result<(), ProtocolError> {
    writer.u128(spec.node_id.to_wire());
    encode_rect(writer, spec.rect);
    writer.u8(control_kind_tag(spec.kind));
    for value in [&spec.name, &spec.value, &spec.label] {
        writer.string(value)?;
    }
    writer.bool(spec.invalid);
    writer.string(&spec.validation_message)?;
    writer.u32(spec.options.len() as u32);
    for option in &spec.options {
        writer.string(&option.value)?;
        writer.string(&option.label)?;
    }
    writer.i32(spec.selected_index as i32);
    writer.string(&spec.placeholder)?;
    writer.optional(spec.form_id, |writer, form| writer.u128(form.to_wire()));
    encode_color(writer, spec.background_color);
    encode_color(writer, spec.text_color);
    encode_color(writer, spec.placeholder_color);
    for color in spec.border_colors {
        encode_color(writer, color);
    }
    encode_edges(writer, spec.border_width);
    writer.f32(spec.border_radius);
    encode_edges(writer, spec.padding);
    encode_font(writer, &spec.font)?;
    encode_optional_string(writer, spec.icon_url.as_deref())?;
    writer.f32(spec.icon_width);
    writer.f32(spec.icon_height);
    writer.bool(spec.authored_content);
    encode_checkable(writer, spec)
}

fn encode_checkable(writer: &mut WireWriter, spec: &ControlSpec) -> Result<(), ProtocolError> {
    if !spec.kind.is_checkable() {
        return match spec.checkable {
            Some(_) => Err(ProtocolError::InvalidPayload("non-checkable state")),
            None => Ok(()),
        };
    }
    let state = spec
        .checkable
        .ok_or(ProtocolError::InvalidPayload("checkable state"))?;
    validate_checkable(spec.kind, &state)?;
    writer.bool(state.checked);
    writer.bool(state.indeterminate);
    writer.bool(state.disabled);
    writer.bool(state.appearance);
    writer.optional(state.accent, encode_color);
    Ok(())
}

fn validate_checkable(kind: ControlKind, state: &CheckableState) -> Result<(), ProtocolError> {
    if kind == ControlKind::Radio && state.indeterminate {
        return Err(ProtocolError::InvalidPayload("radio indeterminate state"));
    }
    Ok(())
}

pub(super) fn decode_control(reader: &mut WireReader<'_>) -> Result<ControlSpec, ProtocolError> {
    let content = decode_content(reader)?;
    let appearance = decode_appearance(reader)?;
    Ok(ControlSpec {
        node_id: content.node_id,
        rect: content.rect,
        kind: content.kind,
        name: content.name,
        value: content.value,
        label: content.label,
        invalid: content.invalid,
        validation_message: content.validation_message,
        options: content.options,
        selected_index: content.selected_index,
        placeholder: content.placeholder,
        form_id: content.form_id,
        background_color: appearance.background_color,
        text_color: appearance.text_color,
        placeholder_color: appearance.placeholder_color,
        border_colors: appearance.border_colors,
        border_width: appearance.border_width,
        border_radius: appearance.border_radius,
        padding: appearance.padding,
        font: appearance.font,
        icon_url: appearance.icon_url,
        icon_width: appearance.icon_width,
        icon_height: appearance.icon_height,
        authored_content: reader.bool()?,
        checkable: decode_checkable(reader, content.kind)?,
    })
}

/// What a control is and holds: the first part of its wire form.
struct ControlContent {
    node_id: NodeId,
    rect: RectF,
    kind: ControlKind,
    name: String,
    value: String,
    label: String,
    invalid: bool,
    validation_message: String,
    options: Vec<SelectOption>,
    selected_index: i64,
    placeholder: String,
    form_id: Option<NodeId>,
}

fn decode_content(reader: &mut WireReader<'_>) -> Result<ControlContent, ProtocolError> {
    let node_id = decode_node_id(reader)?;
    let rect = decode_rect(reader)?;
    let kind = reader.u8().and_then(decode_control_kind)?;
    let [name, value, label] = reader.array(|reader| reader.string(MAX_CONTROL_TEXT_BYTES))?;
    let invalid = reader.bool()?;
    let validation_message = reader.string(MAX_CONTROL_TEXT_BYTES)?;
    let (options, selected_index) = decode_options(reader)?;
    Ok(ControlContent {
        node_id,
        rect,
        kind,
        name,
        value,
        label,
        invalid,
        validation_message,
        options,
        selected_index,
        placeholder: reader.string(MAX_CONTROL_TEXT_BYTES)?,
        form_id: reader.optional(decode_node_id)?,
    })
}

fn decode_options(reader: &mut WireReader<'_>) -> Result<(Vec<SelectOption>, i64), ProtocolError> {
    let count = reader.count(MAX_CONTROL_OPTIONS, "control options")?;
    let options = reader.list(count, |reader| {
        Ok(SelectOption {
            value: reader.string(MAX_CONTROL_TEXT_BYTES)?,
            label: reader.string(MAX_CONTROL_TEXT_BYTES)?,
        })
    })?;
    // -1 travels as no selection; non-negative values must name an option.
    let selected_index = reader.i32()? as i64;
    if selected_index < -1 || (!options.is_empty() && selected_index >= options.len() as i64) {
        return Err(ProtocolError::InvalidPayload("selected option"));
    }
    Ok((options, selected_index))
}

/// How a control is painted: the second part of its wire form.
struct ControlAppearance {
    background_color: Color,
    text_color: Color,
    placeholder_color: Color,
    border_colors: [Color; 4],
    border_width: [f32; 4],
    border_radius: f32,
    padding: [f32; 4],
    font: FontSpec,
    icon_url: Option<String>,
    icon_width: f32,
    icon_height: f32,
}

fn decode_appearance(reader: &mut WireReader<'_>) -> Result<ControlAppearance, ProtocolError> {
    let [background_color, text_color, placeholder_color] = reader.array(decode_color)?;
    Ok(ControlAppearance {
        background_color,
        text_color,
        placeholder_color,
        border_colors: reader.array(decode_color)?,
        border_width: decode_edges(reader)?,
        border_radius: extent(reader, "control radius")?,
        padding: decode_edges(reader)?,
        font: decode_font(reader)?,
        icon_url: decode_optional_string(reader, MAX_URL_BYTES)?,
        icon_width: extent(reader, "control icon width")?,
        icon_height: extent(reader, "control icon height")?,
    })
}

fn decode_checkable(
    reader: &mut WireReader<'_>,
    kind: ControlKind,
) -> Result<Option<CheckableState>, ProtocolError> {
    if !kind.is_checkable() {
        return Ok(None);
    }
    let state = CheckableState {
        checked: reader.bool()?,
        indeterminate: reader.bool()?,
        disabled: reader.bool()?,
        appearance: reader.bool()?,
        accent: reader.optional(decode_color)?,
    };
    validate_checkable(kind, &state)?;
    Ok(Some(state))
}

pub(super) fn encode_form(writer: &mut WireWriter, form: &FormSpec) -> Result<(), ProtocolError> {
    writer.u128(form.node_id.to_wire());
    writer.string(&form.action)?;
    writer.string(&form.method)?;
    writer.u32(form.hidden_fields.len() as u32);
    for (name, value) in &form.hidden_fields {
        writer.string(name)?;
        writer.string(value)?;
    }
    Ok(())
}

pub(super) fn decode_form(reader: &mut WireReader<'_>) -> Result<FormSpec, ProtocolError> {
    let node_id = decode_node_id(reader)?;
    let action = reader.string(MAX_URL_BYTES)?;
    let method = reader.string(32)?;
    let count = reader.count(MAX_FORM_FIELDS, "form fields")?;
    let hidden_fields = reader.list(count, |reader| {
        Ok((
            reader.string(MAX_CONTROL_TEXT_BYTES)?,
            reader.string(MAX_CONTROL_TEXT_BYTES)?,
        ))
    })?;
    Ok(FormSpec {
        node_id,
        action,
        method,
        hidden_fields,
    })
}

fn control_kind_tag(kind: ControlKind) -> u8 {
    match kind {
        ControlKind::Text => 1,
        ControlKind::TextArea => 2,
        ControlKind::Password => 3,
        ControlKind::Search => 4,
        ControlKind::Select => 5,
        ControlKind::Submit => 6,
        ControlKind::Button => 7,
        ControlKind::Reset => 8,
        ControlKind::File => 9,
        ControlKind::Checkbox => 10,
        ControlKind::Radio => 11,
    }
}

fn decode_control_kind(tag: u8) -> Result<ControlKind, ProtocolError> {
    match tag {
        1 => Ok(ControlKind::Text),
        2 => Ok(ControlKind::TextArea),
        3 => Ok(ControlKind::Password),
        4 => Ok(ControlKind::Search),
        5 => Ok(ControlKind::Select),
        6 => Ok(ControlKind::Submit),
        7 => Ok(ControlKind::Button),
        8 => Ok(ControlKind::Reset),
        9 => Ok(ControlKind::File),
        10 => Ok(ControlKind::Checkbox),
        11 => Ok(ControlKind::Radio),
        _ => Err(ProtocolError::InvalidPayload("control kind")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    mod checkables;

    #[test]
    fn file_control_kind_round_trips_without_changing_existing_tags() {
        assert_eq!(control_kind_tag(ControlKind::File), 9);
        assert_eq!(decode_control_kind(9).unwrap(), ControlKind::File);
        for tag in 1..=11 {
            let kind = decode_control_kind(tag).unwrap();
            assert_eq!(control_kind_tag(kind), tag);
        }
        assert!(decode_control_kind(12).is_err());
    }
}
