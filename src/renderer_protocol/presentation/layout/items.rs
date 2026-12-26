//! One tagged display item. Begin and end items of paint groups use tags 7 to 14.

use super::*;

const TEXT: u8 = 3;

pub(super) fn encode_item(
    writer: &mut WireWriter,
    item: &DisplayItem,
) -> Result<(), ProtocolError> {
    match item {
        DisplayItem::NodeBoundary { .. }
        | DisplayItem::PaintBoundary { .. }
        | DisplayItem::CssGradient { .. }
        | DisplayItem::CssBoxShadow { .. }
        | DisplayItem::BeginCssMask { .. }
        | DisplayItem::EmbeddedFrame { .. } => {
            Err(ProtocolError::InvalidPayload("renderer-local paint anchor"))
        }
        DisplayItem::SolidRect {
            rect,
            color,
            radius,
        } => {
            encode_tagged_rect(writer, 1, *rect);
            encode_color(writer, *color);
            writer.f32(*radius);
            Ok(())
        }
        DisplayItem::BorderRect {
            rect,
            widths,
            colors,
            radius,
        } => {
            encode_tagged_rect(writer, 2, *rect);
            encode_edges(writer, *widths);
            for color in colors {
                encode_color(writer, *color);
            }
            writer.f32(*radius);
            Ok(())
        }
        DisplayItem::Text {
            rect,
            text,
            font,
            color,
            link,
            node_id,
            color_owner: _,
            raster_run_id,
            glyphs,
        } => {
            encode_tagged_rect(writer, TEXT, *rect);
            encode_text(writer, text, font, *color, link.as_deref())?;
            writer.optional(*node_id, |writer, node_id| writer.u128(node_id.to_wire()));
            encode_glyphs(writer, *raster_run_id, glyphs);
            Ok(())
        }
        DisplayItem::Image { .. } | DisplayItem::BackgroundImage { .. } => {
            encode_image(writer, item)
        }
        DisplayItem::Control(spec) => {
            writer.u8(6);
            encode_control(writer, spec)
        }
        DisplayItem::BeginClip { .. }
        | DisplayItem::EndClip { .. }
        | DisplayItem::BeginOpacity { .. }
        | DisplayItem::EndOpacity { .. }
        | DisplayItem::BeginTransform { .. }
        | DisplayItem::EndTransform { .. }
        | DisplayItem::BeginMask { .. }
        | DisplayItem::EndMask { .. } => encode_group(writer, item),
    }
}

fn encode_group(writer: &mut WireWriter, item: &DisplayItem) -> Result<(), ProtocolError> {
    match item {
        DisplayItem::BeginOpacity {
            bounds,
            opacity,
            track,
        } => {
            encode_tagged_rect(writer, 7, *bounds);
            writer.f32(*opacity);
            return motion::encode_opacity(writer, track.as_deref());
        }
        DisplayItem::EndOpacity { bounds } => encode_tagged_rect(writer, 8, *bounds),
        DisplayItem::BeginClip { bounds } => encode_tagged_rect(writer, 9, *bounds),
        DisplayItem::EndClip { bounds } => encode_tagged_rect(writer, 10, *bounds),
        DisplayItem::BeginMask { bounds, url } => {
            encode_tagged_rect(writer, 11, *bounds);
            return writer.string(url);
        }
        DisplayItem::EndMask { bounds } => encode_tagged_rect(writer, 12, *bounds),
        DisplayItem::BeginTransform {
            bounds,
            matrix,
            motion,
        } => {
            encode_tagged_rect(writer, 13, *bounds);
            return affine::encode(writer, *matrix)
                .and_then(|()| motion::encode(writer, motion.as_deref()));
        }
        DisplayItem::EndTransform { bounds } => encode_tagged_rect(writer, 14, *bounds),
        _ => return Err(ProtocolError::InvalidPayload("paint group")),
    }
    Ok(())
}

fn encode_image(writer: &mut WireWriter, item: &DisplayItem) -> Result<(), ProtocolError> {
    match item {
        DisplayItem::Image {
            rect,
            clip,
            url,
            alt,
            tint,
            pixelated,
        } => {
            encode_tagged_rect(writer, 4, *rect);
            writer.optional(*clip, encode_rect);
            writer.string(url)?;
            writer.string(alt)?;
            writer.optional(*tint, encode_color);
            writer.bool(*pixelated);
        }
        DisplayItem::BackgroundImage {
            clip_rect,
            tile_rect,
            url,
            repeat_x,
            repeat_y,
            pixelated,
        } => {
            encode_tagged_rect(writer, 5, *clip_rect);
            encode_rect(writer, *tile_rect);
            writer.string(url)?;
            writer.bool(*repeat_x);
            writer.bool(*repeat_y);
            writer.bool(*pixelated);
        }
        _ => return Err(ProtocolError::InvalidPayload("image item")),
    }
    Ok(())
}

fn encode_tagged_rect(writer: &mut WireWriter, tag: u8, rect: RectF) {
    writer.u8(tag);
    encode_rect(writer, rect);
}

fn encode_text(
    writer: &mut WireWriter,
    text: &str,
    font: &FontSpec,
    color: Color,
    link: Option<&str>,
) -> Result<(), ProtocolError> {
    writer.string(text)?;
    encode_font(writer, font)?;
    encode_color(writer, color);
    encode_optional_string(writer, link)
}

fn encode_glyphs(writer: &mut WireWriter, raster_run_id: u64, glyphs: &[PositionedGlyph]) {
    writer.u64(raster_run_id);
    writer.u32(glyphs.len() as u32);
    for glyph in glyphs {
        writer.u32(glyph.raster_id);
        writer.f32(glyph.x);
        writer.f32(glyph.y);
        writer.f32(glyph.width);
        writer.f32(glyph.height);
        writer.bool(glyph.color);
    }
}

pub(super) fn decode_item(reader: &mut WireReader<'_>) -> Result<DisplayItem, ProtocolError> {
    match reader.u8()? {
        1 => decode_solid(reader),
        2 => decode_border(reader),
        TEXT => decode_text(reader),
        4 => decode_image(reader),
        5 => decode_background_image(reader),
        6 => decode_control(reader).map(|spec| DisplayItem::Control(Box::new(spec))),
        tag => decode_group(tag, reader),
    }
}

fn decode_group(tag: u8, reader: &mut WireReader<'_>) -> Result<DisplayItem, ProtocolError> {
    match tag {
        7 => decode_opacity_group(reader),
        8 => decode_rect(reader).map(|bounds| DisplayItem::EndOpacity { bounds }),
        9 => decode_rect(reader).map(|bounds| DisplayItem::BeginClip { bounds }),
        10 => decode_rect(reader).map(|bounds| DisplayItem::EndClip { bounds }),
        11 => decode_mask_group(reader),
        12 => decode_rect(reader).map(|bounds| DisplayItem::EndMask { bounds }),
        13 => decode_transform_group(reader),
        14 => decode_rect(reader).map(|bounds| DisplayItem::EndTransform { bounds }),
        _ => Err(ProtocolError::InvalidPayload("display item tag")),
    }
}

fn decode_opacity_group(reader: &mut WireReader<'_>) -> Result<DisplayItem, ProtocolError> {
    Ok(DisplayItem::BeginOpacity {
        bounds: decode_rect(reader)?,
        opacity: finite(reader.f32()?, 0.0, 1.0, "opacity")?,
        track: motion::decode_opacity(reader)?,
    })
}

fn decode_mask_group(reader: &mut WireReader<'_>) -> Result<DisplayItem, ProtocolError> {
    Ok(DisplayItem::BeginMask {
        bounds: decode_rect(reader)?,
        url: reader.string(MAX_URL_BYTES)?,
    })
}

fn decode_transform_group(reader: &mut WireReader<'_>) -> Result<DisplayItem, ProtocolError> {
    Ok(DisplayItem::BeginTransform {
        bounds: decode_rect(reader)?,
        matrix: affine::decode(reader)?,
        motion: motion::decode(reader)?,
    })
}

fn decode_solid(reader: &mut WireReader<'_>) -> Result<DisplayItem, ProtocolError> {
    Ok(DisplayItem::SolidRect {
        rect: decode_rect(reader)?,
        color: decode_color(reader)?,
        radius: extent(reader, "radius")?,
    })
}

fn decode_border(reader: &mut WireReader<'_>) -> Result<DisplayItem, ProtocolError> {
    Ok(DisplayItem::BorderRect {
        rect: decode_rect(reader)?,
        widths: decode_edges(reader)?,
        colors: reader.array(decode_color)?,
        radius: extent(reader, "radius")?,
    })
}

fn decode_text(reader: &mut WireReader<'_>) -> Result<DisplayItem, ProtocolError> {
    let rect = decode_rect(reader)?;
    let text = reader.string(MAX_RENDERED_TEXT_BYTES)?;
    let font = decode_font(reader)?;
    let color = decode_color(reader)?;
    let link = decode_optional_string(reader, MAX_URL_BYTES)?;
    let node_id = reader.optional(decode_node_id)?;
    let (raster_run_id, glyphs) = decode_glyphs(reader)?;
    Ok(DisplayItem::Text {
        rect,
        text: text.into(),
        font,
        color,
        link: link.map(Into::into),
        node_id,
        color_owner: None,
        raster_run_id,
        glyphs: glyphs.into(),
    })
}

/// The raster run and its glyphs; only a run without glyphs may have no identifier.
fn decode_glyphs(
    reader: &mut WireReader<'_>,
) -> Result<(u64, Vec<PositionedGlyph>), ProtocolError> {
    let raster_run_id = reader.u64()?;
    let count = reader.count(MAX_GLYPHS_PER_TEXT_ITEM, "positioned glyphs")?;
    if count > 0 && raster_run_id == 0 {
        return Err(ProtocolError::InvalidPayload("text raster run identifier"));
    }
    Ok((raster_run_id, reader.list(count, decode_glyph)?))
}

#[inline]
fn decode_glyph(reader: &mut WireReader<'_>) -> Result<PositionedGlyph, ProtocolError> {
    Ok(PositionedGlyph {
        raster_id: reader.u32()?,
        x: coordinate(reader, "glyph x")?,
        y: coordinate(reader, "glyph y")?,
        width: extent(reader, "glyph width")?,
        height: extent(reader, "glyph height")?,
        color: reader.bool()?,
    })
}

fn decode_image(reader: &mut WireReader<'_>) -> Result<DisplayItem, ProtocolError> {
    Ok(DisplayItem::Image {
        rect: decode_rect(reader)?,
        clip: reader.optional(decode_rect)?,
        url: reader.string(MAX_URL_BYTES)?,
        alt: reader.string(MAX_RENDERED_TEXT_BYTES)?,
        tint: reader.optional(decode_color)?,
        pixelated: reader.bool()?,
    })
}

fn decode_background_image(reader: &mut WireReader<'_>) -> Result<DisplayItem, ProtocolError> {
    Ok(DisplayItem::BackgroundImage {
        clip_rect: decode_rect(reader)?,
        tile_rect: decode_rect(reader)?,
        url: reader.string(MAX_URL_BYTES)?,
        repeat_x: reader.bool()?,
        repeat_y: reader.bool()?,
        pixelated: reader.bool()?,
    })
}
