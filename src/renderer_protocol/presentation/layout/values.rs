use super::*;
use crate::engine::css::{FontFeatures, FontVariants};

pub(super) fn encode_rect(writer: &mut WireWriter, rect: RectF) {
    writer.f32(rect.x);
    writer.f32(rect.y);
    writer.f32(rect.width);
    writer.f32(rect.height);
}

pub(super) fn decode_rect(reader: &mut WireReader<'_>) -> Result<RectF, ProtocolError> {
    Ok(RectF {
        x: coordinate(reader, "rect x")?,
        y: coordinate(reader, "rect y")?,
        width: extent(reader, "rect width")?,
        height: extent(reader, "rect height")?,
    })
}

pub(super) fn encode_font(writer: &mut WireWriter, font: &FontSpec) -> Result<(), ProtocolError> {
    writer.string(&font.family)?;
    writer.f32(font.size);
    writer.u16(font.weight);
    writer.bool(font.italic);
    writer.bool(font.underline);
    writer.f32(font.letter_spacing);
    writer.f32(font.word_spacing);
    writer.bool(font.rtl);
    writer.bool(font.kerning);
    writer.u16(font.variants.bits());
    writer.u16(font.features.settings().len() as u16);
    for (tag, value) in font.features.settings() {
        writer.u32(u32::from_be_bytes(*tag));
        writer.u32(*value);
    }
    Ok(())
}

pub(super) fn decode_font(reader: &mut WireReader<'_>) -> Result<FontSpec, ProtocolError> {
    let family = reader.string(MAX_FAMILY_BYTES)?;
    // CSS font sizes are non-negative and may legitimately be zero or subpixel-sized. Text
    // rasterization applies its own implementation floor, but the checked wire contract must not
    // reject valid computed values before the presentation reaches that boundary.
    let size = finite(reader.f32()?, 0.0, 768.0, "font size")?;
    let weight = decode_weight(reader)?;
    let [italic, underline] = reader.array(WireReader::bool)?;
    let letter_spacing = decode_spacing(reader, "letter spacing")?;
    let word_spacing = decode_spacing(reader, "word spacing")?;
    let [rtl, kerning] = reader.array(WireReader::bool)?;
    let variants = decode_variants(reader)?;
    let features = decode_features(reader)?;
    Ok(FontSpec {
        family: family.into(),
        size,
        weight,
        italic,
        underline,
        letter_spacing,
        word_spacing,
        rtl,
        kerning,
        features,
        variants,
    })
}

fn decode_weight(reader: &mut WireReader<'_>) -> Result<u16, ProtocolError> {
    let weight = reader.u16()?;
    (1..=1000)
        .contains(&weight)
        .then_some(weight)
        .ok_or(ProtocolError::InvalidPayload("font weight"))
}

fn decode_spacing(reader: &mut WireReader<'_>, field: &'static str) -> Result<f32, ProtocolError> {
    finite(reader.f32()?, -768.0, 768.0, field)
}

fn decode_variants(reader: &mut WireReader<'_>) -> Result<FontVariants, ProtocolError> {
    FontVariants::from_bits(reader.u16()?)
        .ok_or(ProtocolError::InvalidPayload("font variant flags"))
}

fn decode_features(reader: &mut WireReader<'_>) -> Result<FontFeatures, ProtocolError> {
    let count = reader.u16()? as usize;
    if count > 64 {
        return Err(ProtocolError::InvalidPayload("font feature count"));
    }
    let settings = reader.list(count, |reader| {
        Ok((reader.u32()?.to_be_bytes(), reader.u32()?))
    })?;
    FontFeatures::from_settings(&settings).ok_or(ProtocolError::InvalidPayload("font feature tag"))
}

#[cfg(test)]
mod text_tests;

pub(super) fn encode_edges(writer: &mut WireWriter, values: [f32; 4]) {
    for value in values {
        writer.f32(value);
    }
}

pub(super) fn decode_edges(reader: &mut WireReader<'_>) -> Result<[f32; 4], ProtocolError> {
    reader.array(|reader| extent(reader, "edge"))
}

pub(super) fn encode_color(writer: &mut WireWriter, color: Color) {
    writer.u8(color.red);
    writer.u8(color.green);
    writer.u8(color.blue);
    writer.u8(color.alpha);
}

pub(super) fn decode_color(reader: &mut WireReader<'_>) -> Result<Color, ProtocolError> {
    Ok(Color {
        red: reader.u8()?,
        green: reader.u8()?,
        blue: reader.u8()?,
        alpha: reader.u8()?,
    })
}

pub(super) fn encode_optional_string(
    writer: &mut WireWriter,
    value: Option<&str>,
) -> Result<(), ProtocolError> {
    writer.bool(value.is_some());
    if let Some(value) = value {
        writer.string(value)?;
    }
    Ok(())
}

pub(super) fn decode_optional_string(
    reader: &mut WireReader<'_>,
    maximum: usize,
) -> Result<Option<String>, ProtocolError> {
    reader.optional(|reader| reader.string(maximum))
}

pub(super) fn decode_node_id(reader: &mut WireReader<'_>) -> Result<NodeId, ProtocolError> {
    NodeId::from_wire(reader.u128()?).ok_or(ProtocolError::InvalidPayload("node identifier"))
}

pub(super) fn finite(
    value: f32,
    minimum: f32,
    maximum: f32,
    field: &'static str,
) -> Result<f32, ProtocolError> {
    if value.is_finite() && (minimum..=maximum).contains(&value) {
        Ok(value)
    } else {
        Err(ProtocolError::InvalidPayload(field))
    }
}

/// A signed position inside the presented coordinate range.
pub(super) fn coordinate(
    reader: &mut WireReader<'_>,
    field: &'static str,
) -> Result<f32, ProtocolError> {
    finite(
        reader.f32()?,
        -MAX_PRESENTATION_COORDINATE,
        MAX_PRESENTATION_COORDINATE,
        field,
    )
}

/// A non-negative length inside the presented coordinate range.
pub(super) fn extent(
    reader: &mut WireReader<'_>,
    field: &'static str,
) -> Result<f32, ProtocolError> {
    finite(reader.f32()?, 0.0, MAX_PRESENTATION_COORDINATE, field)
}
