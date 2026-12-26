use super::{PageLoadReport, RendererPresentation, RendererRuntimeUpdate, StyleReport};
use crate::renderer_protocol::ProtocolError;
mod metadata;
mod resources;
mod runtime;

impl RendererPresentation {
    /// Combines queued renderer output while preserving the observable effect of processing each
    /// presentation in order. The latest presentation owns snapshot state, while edge-triggered
    /// runtime output, metrics, and one-shot resources must survive queue compaction. A second
    /// result means the resource union would exceed its budget: deliver both originals in order.
    pub(crate) fn coalesce(
        mut self,
        mut next: RendererPresentation,
    ) -> Result<(RendererPresentation, Option<RendererPresentation>), ProtocolError> {
        if self.document != next.document {
            return Err(ProtocolError::InvalidPayload(
                "presentation coalescing document",
            ));
        }
        if self.revision >= next.revision {
            return Err(ProtocolError::InvalidPayload(
                "presentation coalescing revision",
            ));
        }

        if !metadata::presentation_merge_is_bounded(&self, &next) {
            return Ok((self, Some(next)));
        }
        resources::merge(&mut self, &mut next);
        next.accessibility = self.accessibility.coalesce(next.accessibility)?;
        next.clock_advanced |= self.clock_advanced;
        next.runtime = self.runtime.coalesce(next.runtime)?;
        next.style = self.style.coalesce(next.style);
        next.load = self.load.coalesce(next.load);
        Ok((next, None))
    }

    pub(crate) fn one_shot_resource_bytes(&self) -> usize {
        resources::resource_bytes(self).saturating_add(metadata::runtime_bytes(&self.runtime))
    }
}

impl StyleReport {
    fn coalesce(self, next: Self) -> Self {
        Self {
            invalidated_nodes: self
                .invalidated_nodes
                .saturating_add(next.invalidated_nodes),
            total_styles: self.total_styles.saturating_add(next.total_styles),
            recomputed_styles: self
                .recomputed_styles
                .saturating_add(next.recomputed_styles),
            changed_styles: self.changed_styles.saturating_add(next.changed_styles),
            removed_styles: self.removed_styles.saturating_add(next.removed_styles),
            layout_changed: self.layout_changed || next.layout_changed,
            full_rebuild: self.full_rebuild || next.full_rebuild,
            invalidation_fallbacks: self
                .invalidation_fallbacks
                .saturating_add(next.invalidation_fallbacks),
        }
    }
}

impl PageLoadReport {
    pub(crate) fn coalesce(self, next: Self) -> Self {
        Self {
            parse_micros: self.parse_micros.saturating_add(next.parse_micros),
            html_parse_micros: self
                .html_parse_micros
                .saturating_add(next.html_parse_micros),
            resource_processing_micros: self
                .resource_processing_micros
                .saturating_add(next.resource_processing_micros),
            script_micros: self.script_micros.saturating_add(next.script_micros),
            script_fetch_micros: self
                .script_fetch_micros
                .saturating_add(next.script_fetch_micros),
            style_micros: self.style_micros.saturating_add(next.style_micros),
            layout_micros: self.layout_micros.saturating_add(next.layout_micros),
            text_measure_count: self
                .text_measure_count
                .saturating_add(next.text_measure_count),
            text_shape_cache_hits: self
                .text_shape_cache_hits
                .saturating_add(next.text_shape_cache_hits),
            text_shape_cache_misses: self
                .text_shape_cache_misses
                .saturating_add(next.text_shape_cache_misses),
            text_shape_cache_flushes: self
                .text_shape_cache_flushes
                .saturating_add(next.text_shape_cache_flushes),
            text_shape_cache_entries: next.text_shape_cache_entries,
            font_catalog_micros: self
                .font_catalog_micros
                .saturating_add(next.font_catalog_micros),
            font_select_micros: self
                .font_select_micros
                .saturating_add(next.font_select_micros),
            open_type_shape_micros: self
                .open_type_shape_micros
                .saturating_add(next.open_type_shape_micros),
            glyph_raster_micros: self
                .glyph_raster_micros
                .saturating_add(next.glyph_raster_micros),
            presentation_encode_micros: self
                .presentation_encode_micros
                .saturating_add(next.presentation_encode_micros),
            presentation_decode_micros: self
                .presentation_decode_micros
                .saturating_add(next.presentation_decode_micros),
            layout: self.layout.saturating_add(next.layout),
        }
    }
}

impl RendererRuntimeUpdate {
    pub(crate) fn coalesce(self, mut next: Self) -> Result<(Self, Option<Self>), ProtocolError> {
        if self.document != next.document {
            return Err(ProtocolError::InvalidPayload(
                "runtime-update coalescing document",
            ));
        }
        if !metadata::runtime_merge_is_bounded(&self, &next) {
            return Ok((self, Some(next)));
        }
        next.clock_advanced |= self.clock_advanced;
        next.runtime = self.runtime.coalesce(next.runtime)?;
        next.load = self.load.coalesce(next.load);
        Ok((next, None))
    }

    pub(crate) fn one_shot_resource_bytes(&self) -> usize {
        metadata::runtime_update_overhead(self)
            .saturating_add(metadata::runtime_bytes(&self.runtime))
    }
}

#[cfg(test)]
mod tests;
