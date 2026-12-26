use super::super::super::wire::{WireReader, WireWriter};
use super::*;

mod geometry;
mod style;
use crate::limits::{
    MAX_PAGE_DIAGNOSTIC_BYTES, MAX_PAGE_DIAGNOSTIC_SELECTOR_BYTES, MAX_PAGE_DIAGNOSTIC_SELECTORS,
};
use crate::renderer_protocol::ProtocolError;
use geometry::{decode_optional_rect, decode_rects, encode_optional_rect, encode_rects};
use style::{decode_style, encode_style};

const MAX_MATCHES_PER_SELECTOR: usize = 32;
const MAX_ATTRIBUTES_PER_NODE: usize = 64;
const MAX_DIAGNOSTIC_TEXT_BYTES: usize = 512;
const MAX_RESOURCE_RECTS: usize = 8;
const MAX_COORDINATE: f32 = 10_000_000.0;

pub(in crate::renderer_protocol::presentation) fn encode_diagnostics(
    value: &PageDiagnostics,
) -> Result<Vec<u8>, ProtocolError> {
    let mut writer = WireWriter::new();
    optional_string(
        &mut writer,
        value.error.as_deref(),
        MAX_DIAGNOSTIC_TEXT_BYTES,
    )?;
    if value.error.is_some() && !value.selectors.is_empty() {
        return invalid();
    }
    count(value.selectors.len(), MAX_PAGE_DIAGNOSTIC_SELECTORS)?;
    writer.u32(value.selectors.len() as u32);
    for selector in &value.selectors {
        encode_selector(&mut writer, selector)?;
    }
    let bytes = writer.finish();
    if bytes.len() > MAX_PAGE_DIAGNOSTIC_BYTES {
        return invalid();
    }
    Ok(bytes)
}

pub(in crate::renderer_protocol::presentation) fn decode_diagnostics(
    bytes: &[u8],
) -> Result<PageDiagnostics, ProtocolError> {
    if bytes.len() > MAX_PAGE_DIAGNOSTIC_BYTES {
        return invalid();
    }
    let mut reader = WireReader::new(bytes);
    let error = decode_optional_string(&mut reader, MAX_DIAGNOSTIC_TEXT_BYTES)?;
    let selector_count = bounded_count(&mut reader, MAX_PAGE_DIAGNOSTIC_SELECTORS)?;
    if error.is_some() && selector_count != 0 {
        return invalid();
    }
    let selectors = reader.list(selector_count, decode_selector)?;
    reader.finish()?;
    Ok(PageDiagnostics { error, selectors })
}

fn encode_selector(
    writer: &mut WireWriter,
    value: &SelectorDiagnostics,
) -> Result<(), ProtocolError> {
    if value.selector.is_empty() {
        return invalid();
    }
    string(writer, &value.selector, MAX_PAGE_DIAGNOSTIC_SELECTOR_BYTES)?;
    optional_string(writer, value.error.as_deref(), MAX_DIAGNOSTIC_TEXT_BYTES)?;
    if value.error.is_some()
        && has_matches(value.total_matches, value.truncated, value.matches.len())
    {
        return invalid();
    }
    writer.u64(value.total_matches);
    writer.bool(value.truncated);
    count(value.matches.len(), MAX_MATCHES_PER_SELECTOR)?;
    writer.u32(value.matches.len() as u32);
    for node in &value.matches {
        encode_node(writer, node)?;
    }
    Ok(())
}

/// A selector that failed reports no matches at all.
fn has_matches(total: u64, truncated: bool, retained: usize) -> bool {
    total != 0 || truncated || retained != 0
}

fn decode_selector(reader: &mut WireReader<'_>) -> Result<SelectorDiagnostics, ProtocolError> {
    let selector = reader.string(MAX_PAGE_DIAGNOSTIC_SELECTOR_BYTES)?;
    if selector.is_empty() {
        return invalid();
    }
    let error = decode_optional_string(reader, MAX_DIAGNOSTIC_TEXT_BYTES)?;
    let total_matches = reader.u64()?;
    let truncated = reader.bool()?;
    let match_count = bounded_count(reader, MAX_MATCHES_PER_SELECTOR)?;
    if error.is_some() && has_matches(total_matches, truncated, match_count) {
        return invalid();
    }
    let matches = reader.list(match_count, decode_node)?;
    Ok(SelectorDiagnostics {
        selector,
        error,
        total_matches,
        truncated,
        matches,
    })
}

fn encode_node(writer: &mut WireWriter, value: &NodeDiagnostics) -> Result<(), ProtocolError> {
    writer.u128(value.node_id);
    for text in [&value.tag, &value.id, &value.class] {
        optional_string(writer, text.as_deref(), MAX_DIAGNOSTIC_TEXT_BYTES)?;
    }
    encode_attributes(writer, value)?;
    encode_optional_identity(writer, value.parent.as_ref())?;
    encode_optional_identity(writer, value.composed_parent.as_ref())?;
    writer.u64(value.child_count);
    writer.u64(value.text_length);
    writer.optional(value.shadow_root.as_ref(), |writer, shadow| {
        writer.u64(shadow.child_count);
        writer.u64(shadow.descendant_count);
        writer.u64(shadow.text_length);
    });
    encode_optional_resource(writer, value.element_image.as_ref())?;
    encode_style(writer, &value.style)?;
    encode_optional_rect(writer, value.layout_rect)?;
    encode_optional_rect(writer, value.control_rect)?;
    encode_optional_radius(writer, value.painted_background_radius)
}

fn encode_attributes(
    writer: &mut WireWriter,
    value: &NodeDiagnostics,
) -> Result<(), ProtocolError> {
    writer.u64(value.attribute_count);
    writer.bool(value.attributes_truncated);
    count(value.attributes.len(), MAX_ATTRIBUTES_PER_NODE)?;
    writer.u32(value.attributes.len() as u32);
    for attribute in &value.attributes {
        string(writer, &attribute.name, MAX_DIAGNOSTIC_TEXT_BYTES)?;
        string(writer, &attribute.value, MAX_DIAGNOSTIC_TEXT_BYTES)?;
    }
    validate_retained(
        value.attribute_count,
        value.attributes_truncated,
        value.attributes.len(),
    )
}

/// A truncated list reports more entries than it retains; a whole one reports exactly them.
fn validate_retained(total: u64, truncated: bool, retained: usize) -> Result<(), ProtocolError> {
    if total < retained as u64 || truncated != (total > retained as u64) {
        return invalid();
    }
    Ok(())
}

fn encode_optional_radius(
    writer: &mut WireWriter,
    value: Option<f32>,
) -> Result<(), ProtocolError> {
    writer.bool(value.is_some());
    if let Some(radius) = value {
        writer.f32(nonnegative(radius)?);
    }
    Ok(())
}

fn nonnegative(value: f32) -> Result<f32, ProtocolError> {
    if !value.is_finite() || value < 0.0 {
        return invalid();
    }
    Ok(value)
}

fn decode_node(reader: &mut WireReader<'_>) -> Result<NodeDiagnostics, ProtocolError> {
    let node_id = reader.u128()?;
    let identity = decode_identity(reader)?;
    let attributes = decode_retained(reader, MAX_ATTRIBUTES_PER_NODE, decode_attribute)?;
    let [parent, composed_parent] = reader.array(|reader| reader.optional(decode_identity))?;
    let [child_count, text_length] = reader.array(WireReader::u64)?;
    let shadow_root = reader.optional(decode_shadow_root)?;
    let element_image = decode_optional_resource(reader)?;
    let style = decode_style(reader)?;
    let [layout_rect, control_rect] = reader.array(decode_optional_rect)?;
    Ok(NodeDiagnostics {
        node_id,
        tag: identity.tag,
        id: identity.id,
        class: identity.class,
        attribute_count: attributes.total,
        attributes_truncated: attributes.truncated,
        attributes: attributes.entries,
        parent,
        composed_parent,
        child_count,
        text_length,
        shadow_root,
        element_image,
        style,
        layout_rect,
        control_rect,
        painted_background_radius: reader.optional(|reader| reader.f32().and_then(nonnegative))?,
    })
}

/// Entries kept of a list that may have been longer.
struct Retained<T> {
    total: u64,
    truncated: bool,
    entries: Vec<T>,
}

fn decode_retained<T>(
    reader: &mut WireReader<'_>,
    maximum: usize,
    read: impl Fn(&mut WireReader<'_>) -> Result<T, ProtocolError>,
) -> Result<Retained<T>, ProtocolError> {
    let total = reader.u64()?;
    let truncated = reader.bool()?;
    let count = bounded_count(reader, maximum)?;
    let entries = reader.list(count, read)?;
    validate_retained(total, truncated, count)?;
    Ok(Retained {
        total,
        truncated,
        entries,
    })
}

fn decode_attribute(reader: &mut WireReader<'_>) -> Result<AttributeDiagnostics, ProtocolError> {
    Ok(AttributeDiagnostics {
        name: reader.string(MAX_DIAGNOSTIC_TEXT_BYTES)?,
        value: reader.string(MAX_DIAGNOSTIC_TEXT_BYTES)?,
    })
}

fn decode_shadow_root(reader: &mut WireReader<'_>) -> Result<ShadowRootDiagnostics, ProtocolError> {
    Ok(ShadowRootDiagnostics {
        child_count: reader.u64()?,
        descendant_count: reader.u64()?,
        text_length: reader.u64()?,
    })
}

fn encode_optional_identity(
    writer: &mut WireWriter,
    value: Option<&NodeIdentityDiagnostics>,
) -> Result<(), ProtocolError> {
    writer.bool(value.is_some());
    if let Some(value) = value {
        optional_string(writer, value.tag.as_deref(), MAX_DIAGNOSTIC_TEXT_BYTES)?;
        optional_string(writer, value.id.as_deref(), MAX_DIAGNOSTIC_TEXT_BYTES)?;
        optional_string(writer, value.class.as_deref(), MAX_DIAGNOSTIC_TEXT_BYTES)?;
    }
    Ok(())
}

fn decode_identity(reader: &mut WireReader<'_>) -> Result<NodeIdentityDiagnostics, ProtocolError> {
    Ok(NodeIdentityDiagnostics {
        tag: decode_optional_string(reader, MAX_DIAGNOSTIC_TEXT_BYTES)?,
        id: decode_optional_string(reader, MAX_DIAGNOSTIC_TEXT_BYTES)?,
        class: decode_optional_string(reader, MAX_DIAGNOSTIC_TEXT_BYTES)?,
    })
}

fn encode_optional_resource(
    writer: &mut WireWriter,
    value: Option<&ResourceDiagnostics>,
) -> Result<(), ProtocolError> {
    writer.bool(value.is_some());
    let Some(value) = value else {
        return Ok(());
    };
    string(writer, &value.kind, MAX_DIAGNOSTIC_TEXT_BYTES)?;
    optional_string(writer, value.url.as_deref(), MAX_DIAGNOSTIC_TEXT_BYTES)?;
    optional_string(
        writer,
        value.data_prefix.as_deref(),
        MAX_DIAGNOSTIC_TEXT_BYTES,
    )?;
    writer.bool(value.decoded);
    writer.optional(value.width, WireWriter::u32);
    writer.optional(value.height, WireWriter::u32);
    writer.optional(value.nontransparent_pixels, WireWriter::u64);
    encode_rects(writer, &value.paint_rects)?;
    encode_rects(writer, &value.clipped_paint_rects)?;
    encode_rects(writer, &value.control_rects)
}

fn decode_optional_resource(
    reader: &mut WireReader<'_>,
) -> Result<Option<ResourceDiagnostics>, ProtocolError> {
    if !reader.bool()? {
        return Ok(None);
    }
    let kind = reader.string(MAX_DIAGNOSTIC_TEXT_BYTES)?;
    let [url, data_prefix] =
        reader.array(|reader| decode_optional_string(reader, MAX_DIAGNOSTIC_TEXT_BYTES))?;
    let decoded = reader.bool()?;
    let [width, height] = reader.array(|reader| reader.optional(WireReader::u32))?;
    let nontransparent_pixels = reader.optional(WireReader::u64)?;
    let [paint_rects, clipped_paint_rects, control_rects] = reader.array(decode_rects)?;
    Ok(Some(ResourceDiagnostics {
        kind,
        url,
        data_prefix,
        decoded,
        width,
        height,
        nontransparent_pixels,
        paint_rects,
        clipped_paint_rects,
        control_rects,
    }))
}

fn string(writer: &mut WireWriter, value: &str, maximum: usize) -> Result<(), ProtocolError> {
    if value.len() > maximum {
        return invalid();
    }
    writer.string(value)
}

fn optional_string(
    writer: &mut WireWriter,
    value: Option<&str>,
    maximum: usize,
) -> Result<(), ProtocolError> {
    writer.bool(value.is_some());
    if let Some(value) = value {
        string(writer, value, maximum)?;
    }
    Ok(())
}

fn decode_optional_string(
    reader: &mut WireReader<'_>,
    maximum: usize,
) -> Result<Option<String>, ProtocolError> {
    reader.optional(|reader| reader.string(maximum))
}

fn bounded_count(reader: &mut WireReader<'_>, maximum: usize) -> Result<usize, ProtocolError> {
    reader.count(maximum, INVALID)
}

fn count(value: usize, maximum: usize) -> Result<(), ProtocolError> {
    if value > maximum {
        return invalid();
    }
    Ok(())
}

const INVALID: &str = "page diagnostics";

fn invalid<T>() -> Result<T, ProtocolError> {
    Err(ProtocolError::InvalidPayload(INVALID))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipped_image_rectangles_round_trip_and_remain_bounded() {
        let rect = RectF {
            x: 1.0,
            y: 2.0,
            width: 30.0,
            height: 40.0,
        };
        let mut resource = ResourceDiagnostics {
            clipped_paint_rects: vec![rect],
            ..ResourceDiagnostics::default()
        };
        let mut writer = WireWriter::new();
        encode_optional_resource(&mut writer, Some(&resource)).unwrap();
        let bytes = writer.finish();
        let mut reader = WireReader::new(&bytes);
        assert_eq!(
            decode_optional_resource(&mut reader).unwrap(),
            Some(resource.clone())
        );
        reader.finish().unwrap();
        resource.clipped_paint_rects = vec![rect; MAX_RESOURCE_RECTS + 1];
        assert!(encode_optional_resource(&mut WireWriter::new(), Some(&resource)).is_err());
    }
}
