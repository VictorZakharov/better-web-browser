//! Validated immutable renderer output retained by the browser process.

mod coalescing;
pub(super) mod codec;
mod diagnostics;
#[cfg(test)]
mod image_tests;
mod layout;
mod layout_sanitize;
mod reader;
mod runtime_codec;
mod wheel;
pub use layout::ItemBase;
pub use wheel::{MAX_WHEEL_ACKNOWLEDGEMENTS, WheelAcknowledgement, WheelDecision};

pub use diagnostics::{
    AttributeDiagnostics, CustomPropertyDiagnostics, NodeDiagnostics, NodeIdentityDiagnostics,
    PageDiagnostics, ResourceDiagnostics, SelectorDiagnostics, ShadowRootDiagnostics,
    StyleDiagnostics,
};

use super::{
    AccessibilityUpdate, DocumentId, DocumentNodeId, ProtocolError, ScrollRestorationMode,
};
use crate::document::Document;
use crate::engine::css::Color;
use crate::engine::{DecodedImage, DisplayItem, FormSpec, LayoutOutput};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RuntimeReport {
    pub scripts_executed: u64,
    pub dom_mutations: u64,
    pub errors: Vec<String>,
    pub console: Vec<String>,
    pub diagnostics: Vec<String>,
    pub navigation_url: Option<String>,
    pub navigation_options: crate::navigation::request::NavigationOptions,
    pub viewport_scroll_y: Option<f32>,
    pub viewport_wheel_delta_y: f32,
    pub wheel_acknowledgements: Vec<WheelAcknowledgement>,
    pub wheel_has_blocking_listeners: Option<bool>,
    pub wheel_has_nested_scroll: Option<bool>,
    /// Ordered same-document updates and traversals from one renderer task.
    pub history_actions: Vec<HistoryAction>,
    /// The renderer has applied this browser History input and finished its popstate task.
    pub history_traversal_ack: Option<u64>,
    /// A canceled native EDIT proposal, fenced by the browser's input generation.
    pub native_text_rejection: Option<NativeTextRejection>,
    pub cookie_updates: Vec<String>,
    pub runtime_active: bool,
    pub runtime_stopped: bool,
    pub render_requested: bool,
    pub media: Option<MediaRuntimeReport>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeTextRejection {
    pub sequence: u64,
    pub generation: u32,
    pub target: DocumentNodeId,
    pub value: String,
    pub selection_start: u32,
    pub selection_end: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum HistoryAction {
    Update {
        url: String,
        replace: bool,
        state: Option<String>,
        scroll_y: f32,
    },
    Traverse {
        delta: i32,
    },
    SetScrollRestoration {
        mode: ScrollRestorationMode,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaRuntimeReport {
    pub active: bool,
    pub playing: bool,
    pub ended: bool,
    pub current_time_100ns: u64,
    pub duration_100ns: u64,
    pub backend: String,
    pub mime_type: String,
    pub video_codec: String,
    pub audio_codec: String,
    pub encoded_queue_bytes: u64,
    pub encoded_queue_limit_bytes: u64,
    pub decoded_frame_queue_depth: u16,
    pub decoded_frame_queue_limit: u16,
    pub frames_submitted: u64,
    pub dropped_frames: u64,
    pub width: u32,
    pub height: u32,
    pub failure: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RendererRuntimeUpdate {
    pub document: DocumentId,
    /// True only when this output completes a browser-requested monotonic clock advance.
    pub clock_advanced: bool,
    pub runtime: RuntimeReport,
    pub load: PageLoadReport,
    pub next_timer_micros: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StyleReport {
    pub invalidated_nodes: u64,
    pub total_styles: u64,
    pub recomputed_styles: u64,
    pub changed_styles: u64,
    pub removed_styles: u64,
    pub layout_changed: bool,
    pub full_rebuild: bool,
    pub invalidation_fallbacks: crate::engine::css::InvalidationFallbacks,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PageLoadReport {
    pub parse_micros: u64,
    pub html_parse_micros: u64,
    pub resource_processing_micros: u64,
    pub script_micros: u64,
    pub script_fetch_micros: u64,
    pub style_micros: u64,
    pub layout_micros: u64,
    pub text_measure_count: u64,
    pub text_shape_cache_hits: u64,
    pub text_shape_cache_misses: u64,
    pub text_shape_cache_flushes: u64,
    pub text_shape_cache_entries: u64,
    pub font_catalog_micros: u64,
    pub font_select_micros: u64,
    pub open_type_shape_micros: u64,
    pub glyph_raster_micros: u64,
    pub presentation_encode_micros: u64,
    pub presentation_decode_micros: u64,
    pub layout: crate::engine::layout::LayoutStats,
}

#[derive(Clone, Debug, Default)]
pub struct PresentedLayout {
    pub items: Vec<DisplayItem>,
    pub sticky_layers: Vec<crate::engine::layout::StickyLayer>,
    pub content_height: f32,
    pub background: Color,
    pub forms: Vec<FormSpec>,
}

impl PresentedLayout {
    /// The presented part of `layout`, sanitized; the renderer keeps the layout.
    pub fn from_layout(layout: &LayoutOutput) -> Self {
        layout_sanitize::sanitize(layout)
    }

    pub fn into_layout(self) -> LayoutOutput {
        LayoutOutput {
            fixed_layers: Default::default(),
            transformed: Default::default(),
            sticky_offsets: Default::default(),
            sticky_layers: self.sticky_layers,
            scroll_boxes: Default::default(),
            clip_paths: Default::default(),
            hit_excluded: Default::default(),
            items: self.items,
            content_height: self.content_height,
            background: self.background,
            forms: self
                .forms
                .into_iter()
                .map(|form| (form.node_id, form))
                .collect(),
            omitted_contents: Vec::new(),
            node_bounds: Default::default(),
            resize_boxes: Default::default(),
            fragments: Default::default(),
            node_paint_order: Default::default(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct PresentedImage {
    pub url: String,
    pub image: DecodedImage,
}

/// A renderer-rasterized glyph resource. Mask glyphs are tinted by the browser while color
/// glyphs (for example emoji) retain their renderer-produced premultiplied BGRA pixels.
#[derive(Clone, Debug)]
pub struct PresentedGlyphRaster {
    pub id: u32,
    pub image: DecodedImage,
    pub color: bool,
}
#[derive(Clone, Debug)]
pub struct RendererPresentation {
    pub document: DocumentId,
    pub revision: u64,
    /// True only when this output completes a browser-requested monotonic clock advance.
    pub clock_advanced: bool,
    pub title: String,
    pub final_url: String,
    pub status: u16,
    pub character_set: String,
    pub reader: Document,
    pub layout: PresentedLayout,
    pub images: Vec<PresentedImage>,
    /// Complete current GPU Canvas set; newer snapshots replace it atomically.
    pub gpu_canvases: Vec<super::PresentedGpuCanvas>,
    /// Previously sent image keys no longer owned by this document revision.
    pub retired_image_keys: Vec<String>,
    pub glyph_epoch: u64,
    pub glyphs: Vec<PresentedGlyphRaster>,
    pub runtime: RuntimeReport,
    pub style: StyleReport,
    pub load: PageLoadReport,
    pub page_diagnostics: PageDiagnostics,
    pub accessibility: AccessibilityUpdate,
    pub next_timer_micros: Option<u64>,
}

impl RendererPresentation {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        codec::encode(self, None)
    }

    /// The length of `encode()`'s payload, or its error, without building it.
    pub fn encoded_len(&self) -> Result<usize, ProtocolError> {
        codec::encoded_len(self)
    }

    /// Encodes the display items as edits to `base`, the items of this document's previous
    /// presentation, which the decoder must be given; see `layout::splice`.
    pub fn encode_with_base(&self, base: Option<ItemBase<'_>>) -> Result<Vec<u8>, ProtocolError> {
        codec::encode(self, base)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, ProtocolError> {
        codec::decode(bytes, None)
    }

    pub fn decode_with_base(
        bytes: &[u8],
        base: Option<ItemBase<'_>>,
    ) -> Result<Self, ProtocolError> {
        codec::decode(bytes, base)
    }
}

#[cfg(test)]
mod tests;
