use super::*;

const MAX_CUSTOM_PROPERTIES: usize = 64;

pub(super) fn encode_style(
    writer: &mut WireWriter,
    value: &StyleDiagnostics,
) -> Result<(), ProtocolError> {
    for text in [
        &value.display,
        &value.position,
        &value.float,
        &value.flex_direction,
        &value.flex_basis,
        &value.align_items,
        &value.justify_content,
        &value.list_style_type,
        &value.width,
        &value.height,
        &value.min_width,
        &value.max_width,
        &value.min_height,
        &value.max_height,
        &value.border_radius,
        &value.background_color,
    ] {
        string(writer, text, MAX_DIAGNOSTIC_TEXT_BYTES)?;
    }
    writer.bool(value.visibility);
    writer.f32(valid_opacity(value.opacity)?);
    writer.bool(value.overflow_hidden);
    writer.bool(value.flex_wrap);
    for number in [value.flex_grow, value.flex_shrink] {
        writer.f32(nonnegative(number)?);
    }
    encode_optional_resource(writer, value.background_image.as_ref())?;
    encode_optional_resource(writer, value.mask_image.as_ref())?;
    encode_custom_properties(writer, value)
}

fn encode_custom_properties(
    writer: &mut WireWriter,
    value: &StyleDiagnostics,
) -> Result<(), ProtocolError> {
    writer.u64(value.custom_property_count);
    writer.bool(value.custom_properties_truncated);
    count(value.custom_properties.len(), MAX_CUSTOM_PROPERTIES)?;
    writer.u32(value.custom_properties.len() as u32);
    for property in &value.custom_properties {
        string(writer, &property.name, MAX_DIAGNOSTIC_TEXT_BYTES)?;
        string(writer, &property.value, MAX_DIAGNOSTIC_TEXT_BYTES)?;
    }
    validate_retained(
        value.custom_property_count,
        value.custom_properties_truncated,
        value.custom_properties.len(),
    )
}

fn valid_opacity(opacity: f32) -> Result<f32, ProtocolError> {
    if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
        return invalid();
    }
    Ok(opacity)
}

pub(super) fn decode_style(reader: &mut WireReader<'_>) -> Result<StyleDiagnostics, ProtocolError> {
    let [
        display,
        position,
        float,
        flex_direction,
        flex_basis,
        align_items,
        justify_content,
        list_style_type,
        width,
        height,
        min_width,
        max_width,
        min_height,
        max_height,
        border_radius,
        background_color,
    ] = reader.array(|reader| reader.string(MAX_DIAGNOSTIC_TEXT_BYTES))?;
    let visibility = reader.bool()?;
    let opacity = reader.f32().and_then(valid_opacity)?;
    let [overflow_hidden, flex_wrap] = reader.array(WireReader::bool)?;
    let [flex_grow, flex_shrink] = reader.array(WireReader::f32)?;
    nonnegative(flex_grow).and_then(|_| nonnegative(flex_shrink))?;
    let [background_image, mask_image] = reader.array(decode_optional_resource)?;
    let custom_properties = decode_retained(reader, MAX_CUSTOM_PROPERTIES, decode_custom_property)?;
    Ok(StyleDiagnostics {
        display,
        position,
        float,
        flex_direction,
        flex_wrap,
        flex_grow,
        flex_shrink,
        flex_basis,
        align_items,
        justify_content,
        visibility,
        opacity,
        overflow_hidden,
        list_style_type,
        width,
        height,
        min_width,
        max_width,
        min_height,
        max_height,
        border_radius,
        background_color,
        background_image,
        mask_image,
        custom_property_count: custom_properties.total,
        custom_properties_truncated: custom_properties.truncated,
        custom_properties: custom_properties.entries,
    })
}

fn decode_custom_property(
    reader: &mut WireReader<'_>,
) -> Result<CustomPropertyDiagnostics, ProtocolError> {
    Ok(CustomPropertyDiagnostics {
        name: reader.string(MAX_DIAGNOSTIC_TEXT_BYTES)?,
        value: reader.string(MAX_DIAGNOSTIC_TEXT_BYTES)?,
    })
}
