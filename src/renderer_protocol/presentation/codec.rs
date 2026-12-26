use super::super::wire::{WireReader, WireWriter};
use super::diagnostics::{decode_diagnostics, encode_diagnostics};
use super::layout::{ItemBase, decode_layout, encode_layout};
use super::reader::{decode_reader, encode_reader};
pub(in crate::renderer_protocol) use super::runtime_codec::{decode_runtime, encode_runtime};
use super::*;
use crate::engine::css::InvalidationFallbacks;
use crate::engine::layout::LayoutStats;
use crate::limits::{
    MAX_PAGE_DIAGNOSTIC_BYTES, MAX_RENDERED_TEXT_BYTES, MAX_RENDERER_PRESENTATION_BYTES,
    MAX_URL_BYTES,
};

mod resources;

pub(super) fn encode(
    value: &RendererPresentation,
    base: Option<ItemBase<'_>>,
) -> Result<Vec<u8>, ProtocolError> {
    let mut writer = WireWriter::new();
    encode_into(&mut writer, value, base)?;
    Ok(writer.finish())
}

/// The length of `encode(value, None)`, or its error, without building the payload.
pub(super) fn encoded_len(value: &RendererPresentation) -> Result<usize, ProtocolError> {
    let mut writer = WireWriter::counting();
    encode_into(&mut writer, value, None)?;
    Ok(writer.len())
}

fn encode_into(
    writer: &mut WireWriter,
    value: &RendererPresentation,
    base: Option<ItemBase<'_>>,
) -> Result<(), ProtocolError> {
    resources::validate(value)?;
    encode_head(writer, value)?;
    encode_reports(writer, value)?;
    value.accessibility.encode_into(writer)?;
    writer.optional(value.next_timer_micros, WireWriter::u64);
    encode_layout(writer, &value.layout, base)?;
    resources::encode(writer, value)?;
    if writer.len() > MAX_RENDERER_PRESENTATION_BYTES {
        return Err(ProtocolError::PayloadTooLarge(writer.len() as u32));
    }
    Ok(())
}

fn encode_head(writer: &mut WireWriter, value: &RendererPresentation) -> Result<(), ProtocolError> {
    writer.u64(value.document.get());
    writer.u64(value.revision);
    writer.bool(value.clock_advanced);
    writer.string(&value.title)?;
    writer.string(&value.final_url)?;
    writer.u16(value.status);
    writer.string(&value.character_set)?;
    encode_reader(writer, &value.reader)
}

fn encode_reports(
    writer: &mut WireWriter,
    value: &RendererPresentation,
) -> Result<(), ProtocolError> {
    encode_runtime(writer, &value.runtime)?;
    encode_style(writer, value.style);
    encode_load(writer, value.load);
    writer.bytes(&encode_diagnostics(&value.page_diagnostics)?)
}

pub(super) fn decode(
    bytes: &[u8],
    base: Option<ItemBase<'_>>,
) -> Result<RendererPresentation, ProtocolError> {
    if bytes.len() > MAX_RENDERER_PRESENTATION_BYTES {
        return Err(ProtocolError::PayloadTooLarge(bytes.len() as u32));
    }
    let mut reader = WireReader::new(bytes);
    let head = decode_head(&mut reader)?;
    let reports = decode_reports(&mut reader)?;
    let accessibility = AccessibilityUpdate::decode_from(&mut reader)?;
    let next_timer_micros = reader.optional(WireReader::u64)?;
    let layout = decode_layout(&mut reader, base)?;
    let resources = resources::decode(&mut reader)?;
    reader.finish()?;
    Ok(RendererPresentation {
        document: head.document,
        revision: head.revision,
        clock_advanced: head.clock_advanced,
        title: head.title,
        final_url: head.final_url,
        status: head.status,
        character_set: head.character_set,
        reader: head.reader,
        layout,
        images: resources.images,
        gpu_canvases: resources.gpu_canvases,
        retired_image_keys: resources.retired_image_keys,
        glyph_epoch: resources.glyph_epoch,
        glyphs: resources.glyphs,
        runtime: reports.runtime,
        style: reports.style,
        load: reports.load,
        page_diagnostics: reports.page_diagnostics,
        accessibility,
        next_timer_micros,
    })
}

/// The document's identity, response line and Reader content, first in the payload.
struct Head {
    document: DocumentId,
    revision: u64,
    clock_advanced: bool,
    title: String,
    final_url: String,
    status: u16,
    character_set: String,
    reader: Document,
}

fn decode_head(reader: &mut WireReader<'_>) -> Result<Head, ProtocolError> {
    let head = Head {
        document: reader.document()?,
        revision: reader.nonzero("zero presentation revision")?,
        clock_advanced: reader.bool()?,
        title: reader.string(MAX_RENDERED_TEXT_BYTES)?,
        final_url: reader.string(MAX_URL_BYTES)?,
        status: reader.u16()?,
        character_set: reader.string(256)?,
        reader: decode_reader(reader)?,
    };
    if head.reader.source_url != head.final_url {
        return Err(ProtocolError::InvalidPayload("reader document URL"));
    }
    Ok(head)
}

struct Reports {
    runtime: RuntimeReport,
    style: StyleReport,
    load: PageLoadReport,
    page_diagnostics: PageDiagnostics,
}

fn decode_reports(reader: &mut WireReader<'_>) -> Result<Reports, ProtocolError> {
    Ok(Reports {
        runtime: decode_runtime(reader)?,
        style: decode_style(reader)?,
        load: decode_load(reader)?,
        page_diagnostics: decode_diagnostics(&reader.bytes(MAX_PAGE_DIAGNOSTIC_BYTES)?)?,
    })
}

fn encode_style(writer: &mut WireWriter, report: StyleReport) {
    writer.u64(report.invalidated_nodes);
    writer.u64(report.total_styles);
    writer.u64(report.recomputed_styles);
    writer.u64(report.changed_styles);
    writer.u64(report.removed_styles);
    writer.bool(report.layout_changed);
    writer.bool(report.full_rebuild);
    for value in report.invalidation_fallbacks.to_fields() {
        writer.u64(value);
    }
}

fn decode_style(reader: &mut WireReader<'_>) -> Result<StyleReport, ProtocolError> {
    let [
        invalidated_nodes,
        total_styles,
        recomputed_styles,
        changed_styles,
        removed_styles,
    ] = reader.array(WireReader::u64)?;
    let [layout_changed, full_rebuild] = reader.array(WireReader::bool)?;
    Ok(StyleReport {
        invalidated_nodes,
        total_styles,
        recomputed_styles,
        changed_styles,
        removed_styles,
        layout_changed,
        full_rebuild,
        invalidation_fallbacks: InvalidationFallbacks::from_fields(reader.array(WireReader::u64)?),
    })
}

pub(in crate::renderer_protocol) fn encode_load(writer: &mut WireWriter, report: PageLoadReport) {
    writer.u64(report.parse_micros);
    writer.u64(report.html_parse_micros);
    writer.u64(report.resource_processing_micros);
    writer.u64(report.script_micros);
    writer.u64(report.script_fetch_micros);
    writer.u64(report.style_micros);
    writer.u64(report.layout_micros);
    writer.u64(report.text_measure_count);
    writer.u64(report.text_shape_cache_hits);
    writer.u64(report.text_shape_cache_misses);
    writer.u64(report.text_shape_cache_flushes);
    writer.u64(report.text_shape_cache_entries);
    writer.u64(report.font_catalog_micros);
    writer.u64(report.font_select_micros);
    writer.u64(report.open_type_shape_micros);
    writer.u64(report.glyph_raster_micros);
    writer.u64(report.presentation_encode_micros);
    writer.u64(report.presentation_decode_micros);
    for value in report.layout.to_fields() {
        writer.u64(value);
    }
}

pub(in crate::renderer_protocol) fn decode_load(
    reader: &mut WireReader<'_>,
) -> Result<PageLoadReport, ProtocolError> {
    let [
        parse_micros,
        html_parse_micros,
        resource_processing_micros,
        script_micros,
        script_fetch_micros,
        style_micros,
        layout_micros,
        text_measure_count,
        text_shape_cache_hits,
        text_shape_cache_misses,
        text_shape_cache_flushes,
        text_shape_cache_entries,
        font_catalog_micros,
        font_select_micros,
        open_type_shape_micros,
        glyph_raster_micros,
        presentation_encode_micros,
        presentation_decode_micros,
    ] = reader.array(WireReader::u64)?;
    Ok(PageLoadReport {
        parse_micros,
        html_parse_micros,
        resource_processing_micros,
        script_micros,
        script_fetch_micros,
        style_micros,
        layout_micros,
        text_measure_count,
        text_shape_cache_hits,
        text_shape_cache_misses,
        text_shape_cache_flushes,
        text_shape_cache_entries,
        font_catalog_micros,
        font_select_micros,
        open_type_shape_micros,
        glyph_raster_micros,
        presentation_encode_micros,
        presentation_decode_micros,
        layout: LayoutStats::from_fields(reader.array(WireReader::u64)?),
    })
}
