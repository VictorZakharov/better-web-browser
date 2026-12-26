//! Renderer-owned document, DOM, JavaScript realm, decoded resources, and layout state.

mod accessibility;
mod canvas_paint;
mod color_paint;
mod diagnostics;
mod document_streams;
mod dynamic_scripts;
mod fetch;
mod file_picker;
mod font_actions;
mod frames_paint;
mod fullscreen;
mod geometry;
mod graph_audio;
mod image_deltas;
mod interaction;
mod load;
mod media;
mod media_environment;
mod navigation;
mod parser_scripts;
mod parsing;
mod pointer_lock;
mod presentation;
mod rendering;
mod reporting;
mod resources;
mod scheduling;
mod text;
mod viewport;
mod wake_lock;
mod workers;

use self::accessibility::RendererAccessibility;
use self::dynamic_scripts::{PendingDynamicScriptFetch, advance_dynamic_script_slice};
use self::reporting::{
    merge_outcome, micros, runtime_report, runtime_report_with_wheel, style_report,
};
use self::resources::{PendingResourceFetch, discard_resource_preloads, start_resource_preloads};
pub(super) use self::text::RendererTextSystem;
use self::workers::RendererWorkers;
use super::connection::ChildConnection;
use crate::engine::{
    MediaEnvironment, Page, PageResource, ScriptFetchAction, ScriptKind, ScriptOutcome,
    ScriptRuntime, ScriptWorkerAction, StyleRefreshStats, layout_page_with_style_viewport,
};
use crate::limits::{
    MAX_POST_LOAD_TIMER_CALLBACKS, MAX_RUNTIME_REPORT_ENTRIES, MAX_URL_BYTES, PAGE_RESOURCE_BUDGET,
};
use crate::renderer_protocol::{
    DocumentId, DocumentStart, DocumentState, PageLoadReport, PresentedImage, PresentedLayout,
    RendererPresentation, RendererRuntimeUpdate, WheelAcknowledgement,
};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

pub(super) enum LoadResult {
    Ready(Box<DocumentRuntime>, AdvanceResult),
    Navigate(String, Box<RendererTextSystem>),
}

pub(super) enum AdvanceResult {
    EncodingRestart,
    Presentation(Box<RendererPresentation>),
    Runtime(Box<RendererRuntimeUpdate>),
}

pub(super) struct DocumentRuntime {
    id: DocumentId,
    status: u16,
    page: Page,
    reader: crate::document::Document,
    script_runtime: Option<ScriptRuntime>,
    viewport: crate::renderer_protocol::PresentedViewport,
    overflow_guess: viewport::OverflowGuess,
    text: Rc<RefCell<RendererTextSystem>>,
    script_layout_page: Rc<RefCell<Page>>,
    script_layout_viewport: Rc<Cell<crate::renderer_protocol::PresentedViewport>>,
    layout: crate::engine::LayoutOutput,
    frame_paint: Vec<frames_paint::PaintedFrame>,
    loaded_resources: HashSet<PageResource>,
    preload_cache: HashMap<resources::preloads::PreloadKey, crate::fetch::FetchResponse>,
    preload_cache_bytes: usize,
    resource_budget: u64,
    pending_fetches: Vec<ScriptFetchAction>,
    pending_websockets: Vec<crate::engine::ScriptWebSocketAction>,
    pending_databases: Vec<crate::engine::ScriptDatabaseAction>,
    pending_speech_requests: Vec<crate::engine::ScriptSpeechAction>,
    pending_notification_requests: Vec<crate::engine::ScriptNotificationAction>,
    pending_protocol_handler_requests: Vec<crate::engine::ScriptProtocolHandlerAction>,
    pending_permission_requests: Vec<crate::renderer_protocol::PermissionRequest>,
    pending_geolocation_requests: Vec<crate::engine::ScriptGeolocationAction>,
    pending_media_device_requests: Vec<crate::engine::ScriptMediaDeviceAction>,
    pending_sensor_requests: Vec<crate::engine::ScriptSensorAction>,
    pending_clipboard_requests: Vec<crate::engine::ScriptClipboardAction>,
    pending_credential_requests: Vec<crate::engine::ScriptCredentialAction>,
    pending_device_requests: Vec<crate::engine::ScriptDeviceAction>,
    file_pickers: HashMap<u64, crate::renderer_protocol::FileSelectionAssembler>,
    active_script_fetches: HashMap<u64, u32>,
    pending_worker_actions: Vec<ScriptWorkerAction>,
    deferred_network_load: PageLoadReport,
    workers: RendererWorkers,
    parser_scripts: parser_scripts::ParserScripts,
    parser: Option<parsing::DocumentParser>,
    navigation: Option<navigation::StreamingInput>,
    pending_dynamic_script_fetch: Vec<PendingDynamicScriptFetch>,
    pending_resource_preloads: Vec<PendingResourceFetch>,
    /// Pictures decoded for the responses about to be installed, by request.
    decoded_images: HashMap<u64, Result<crate::engine::DecodedImage, String>>,
    resource_render_pending: bool,
    resource_event_pending: bool,
    resource_style_refresh_pending: bool,
    resource_non_style_render_pending: bool,
    lifecycle: crate::renderer_protocol::DocumentLifecycle,
    accessibility: RendererAccessibility,
    accessibility_selection: Option<(crate::engine::dom::NodeId, u32, u32)>,
    accessibility_values: HashMap<crate::engine::dom::NodeId, String>,
    focused_node: Option<crate::engine::dom::NodeId>,
    pointer_down: [Option<crate::engine::dom::NodeId>; 3],
    scroll_drag: Option<(crate::engine::dom::NodeId, bool, f32, f32)>,
    scriptless_pointer_path: Vec<crate::engine::dom::NodeRef>,
    last_input_sequence: u64,
    native_text_generation: u32,
    last_acknowledged_revision: u64,
    revision: u64,
    sent_images: HashSet<String>,
    /// Arrived images a presentation leaves for the next full frame; see `image_arrivals`.
    withheld_images: HashSet<String>,
    last_served_image_key: Option<String>,
    image_budget_warning_sent: bool,
    diagnostic_selectors: Vec<String>,
    prefers_dark_color_scheme: bool,
    media: Option<media::MediaPlayback>,
    media_captions:
        HashMap<crate::engine::dom::NodeId, Vec<crate::engine::script::ScriptCaptionCue>>,
    media_activation: media::MediaActivation,
    media_failure: Option<String>,
    pending_media_action: Option<media::PendingMediaAction>,
    graph_audio_stream: Option<u32>,
    graph_audio_last_stream_id: u32,
    graph_audio_admitted_frames: u64,
    graph_audio_health_reported: Option<Instant>,
    pending_graph_audio_chunk: Option<crate::engine::script::ScriptGraphAudioAction>,
    pending_graph_audio_start: Option<u32>,
    pending_graph_audio_close: Option<(u32, u64)>,
    pending_async_outcome: ScriptOutcome,
    resource_events: resources::events::ResourceEvents,
    geometry_observers_pending: bool,
    pending_viewport_scroll_event: bool,
    resize_observers_pending: bool,
    rendering: rendering::RenderBlocking,
    color_paint: color_paint::PendingColorPaint,
}

impl DocumentRuntime {
    pub(super) fn id(&self) -> DocumentId {
        self.id
    }

    pub(super) fn source_url(&self) -> &str {
        &self.page.source_url
    }

    pub(super) fn replace_cookie_snapshot(&mut self, version: u64, header: &str) {
        if let Some(runtime) = self.script_runtime.as_mut() {
            runtime.replace_cookie_snapshot(version, header);
        }
    }

    pub(super) fn replace_storage_snapshot(
        &mut self,
        area: crate::storage::StorageAreaKind,
        snapshot: crate::storage::StorageAreaSnapshot,
    ) -> Result<(), String> {
        if let Some(runtime) = self.script_runtime.as_mut() {
            runtime
                .replace_storage_snapshot(area, snapshot)
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    pub(super) fn synchronize_storage(
        &mut self,
        update: crate::storage::StorageUpdate,
    ) -> Result<bool, String> {
        match self.script_runtime.as_mut() {
            Some(runtime) => runtime
                .synchronize_storage(update)
                .map_err(|error| error.to_string()),
            None => Ok(false),
        }
    }

    pub(super) fn into_text(mut self) -> RendererTextSystem {
        self.script_runtime.take();
        let mut text = match Rc::try_unwrap(self.text) {
            Ok(text) => text.into_inner(),
            Err(_) => unreachable!("script layout callback outlived its runtime"),
        };
        text.reset_for_navigation();
        text
    }
}
