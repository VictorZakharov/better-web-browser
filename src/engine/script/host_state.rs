//! Per-document native state shared with the V8 realm.

use super::types::ScriptPolicyUpdate;
use super::*;
use crate::engine::MediaEnvironment;
use crate::navigation::resolve_url;

mod animation_frames;
mod base_url;
mod canvas_poll;
pub(super) mod canvas_presentation;
mod capture;
mod cookies;
mod csp;
mod detached_trees;
mod fetches;
mod focus;
mod font_environment;
pub(super) mod frame_viewport;
pub(crate) mod geometry;
mod mutations;
mod ownership;
mod sandbox;
mod scripts;
mod storage;
mod task_scheduling;

pub(super) use detached_trees::Sweep;

use crate::storage::{StorageProjection, StorageWrite};

#[derive(Debug)]
pub(super) struct PendingModuleEvaluation {
    pub(super) source_url: String,
}

#[derive(Debug)]
pub(super) struct CompletedModuleEvaluation {
    pub(super) pending: PendingModuleEvaluation,
    pub(super) result: Result<(), String>,
}

pub(super) struct HostState {
    pub(super) document: NodeRef,
    pub(super) named_property_index: super::dom_host::NamedPropertyIndex,
    pub(super) document_url: String,
    // Browsing-context state survives child Document/Window replacement.
    pub(super) browsing_context_name: Rc<RefCell<String>>,
    pub(super) about_base_url: Option<String>,
    pub(super) inherited_url: Option<String>,
    pub(super) document_origin: crate::fetch::Origin,
    pub(super) sandbox: sandbox::Sandbox,
    pub(super) embedded: bool,
    pub(super) frame_active: Option<Rc<std::cell::Cell<bool>>>,
    pub(super) fetch_client: crate::fetch::RequestClient,
    pub(super) policy: std::sync::Arc<crate::fetch::csp::PolicyContainer>,
    pub(super) processed_csp_meta: HashSet<NodeId>,
    pub(super) pending_policy_updates: Vec<ScriptPolicyUpdate>,
    api_base_cache: RefCell<Option<base_url::CachedBaseUrl>>,
    pub(super) pointer_path: Vec<NodeRef>,
    pub(super) focused_node: Option<NodeRef>,
    pub(super) document_character_set: String,
    pub(super) stylesheet_sources: Vec<crate::engine::css::StylesheetSource>,
    pub(super) loaded_css_font_urls: HashSet<String>,
    pub(super) loaded_web_fonts: Vec<crate::engine::WebFont>,
    #[cfg(windows)]
    pub(super) canvas_text: Option<super::canvas_host::text::CanvasTextFonts>,
    pub(super) module_loader: Rc<module_loader::WebModuleLoader>,
    pub(super) nodes: HashMap<u32, NodeRef>,
    pub(super) node_ids: HashMap<NodeId, u32>,
    pub(super) detached_trees: detached_trees::DetachedTrees,
    pub(super) documents: Rc<RefCell<ownership::DocumentRegistry>>,
    pub(super) next_node_id: u32,
    pub(super) mutation_count: usize,
    pub(super) unrendered_mutation_count: usize,
    pub(super) task_mutations: task_mutation_profile::TaskMutationProfile,
    pub(super) task_started: Option<Instant>,
    pub(super) performance_clock: super::performance_clock::PerformanceClock,
    pub(super) console: Vec<String>,
    pub(super) compression_streams: super::host_call::compression_host::CompressionStreams,
    pub(super) audio_decodes: super::audio_decode::AudioDecodes,
    pub(super) audio_renderer: Option<super::audio_render::AudioRenderControl>,
    pub(super) audio_render_thread_available: bool,
    pub(super) audio_codecs: super::audio_codecs::AudioCodecs,
    pub(super) video_codecs: super::video_codecs::VideoCodecs,
    pub(super) image_frames: super::image_frames::ImageFrames,
    pub(super) media_images: super::media_host::images::MediaImages,
    pub(super) element_images: super::canvas_host::element_images::ElementImages,
    pub(super) webgl: super::canvas_host::webgl::Contexts,
    pub(super) webgpu: super::canvas_host::webgpu::WebGpu,
    pub(super) canvas_presentations: canvas_presentation::Transfers,
    pub(super) canvas_poll: canvas_poll::CanvasPoll,
    pub(super) gpu_canvas_enabled: bool,
    pub(super) gpu_canvas_fallback: bool,
    pub(super) media_recorders: super::media_recorder::MediaRecorders,
    pub(super) text_decoders: super::text_encoding_host::TextDecoders,
    pub(super) navigation_url: Option<String>,
    pub(super) navigation_options: crate::navigation::request::NavigationOptions,
    pub(super) form_plans: super::host_call::navigation::FormPlans,
    pub(super) user_input_active: bool,
    pub(super) file_picker_activation_consumed: bool,
    pub(super) audio_activated: bool,
    pub(super) audio_activation_notified: bool,
    pub(super) viewport_scroll_y: Option<f32>,
    pub(super) history_actions: Vec<ScriptHistoryAction>,
    pub(super) cookie_header: String,
    pub(super) cookie_version: u64,
    pub(super) cookie_updates: Vec<String>,
    pub(super) local_storage: StorageProjection,
    pub(super) session_storage: StorageProjection,
    pub(super) storage_updates: Vec<StorageWrite>,
    pub(super) storage_event: Option<super::runtime::document_lifecycle::StorageEventTask>,
    pub(super) executed: usize,
    // Shared with the embedder: nested synchronous evaluation cannot borrow ScriptRuntime.
    pub(super) script_bytes: Rc<std::cell::Cell<usize>>,
    pub(super) diagnostics: Vec<String>,
    pub(super) host_call_profile: super::host_profiling::HostCallProfile,
    pub(super) host_call_routes: super::host_call::Routes,
    pub(super) parser_write_session: Option<super::parser_writes::ParserWriteSession>,
    pub(super) document_streams: super::document_streams::DocumentStreams,
    pub(super) pending_dynamic_scripts: super::dynamic_scripts::queue::ScriptQueue,
    pub(super) module_jobs: super::dynamic_modules::ModuleJobs,
    pub(super) next_module_evaluation_id: u32,
    pub(super) pending_module_evaluations: HashMap<u32, PendingModuleEvaluation>,
    pub(super) prepared_script_external: HashMap<NodeId, bool>,
    pub(super) completed_module_evaluations: Vec<CompletedModuleEvaluation>,
    pub(super) document_load: super::runtime::document_lifecycle::DocumentLoad,
    pub(super) fetch_identifiers: Rc<RefCell<fetches::FetchIdentifiers>>,
    pub(super) pending_fetch_actions: Vec<ScriptFetchAction>,
    /// Conservative per-realm keepalive admission until the browser acknowledges a transfer.
    pub(super) beacon_queued_bytes: usize,
    pub(super) beacon_queued_count: usize,
    #[cfg(windows)]
    pub(super) peer_connections: super::network::peer_connections::PeerConnections,
    pub(super) pending_websocket_actions: Vec<super::network::ScriptWebSocketAction>,
    pub(super) pending_database_actions: Vec<super::network::ScriptDatabaseAction>,
    pub(super) pending_speech_actions: Vec<super::types::ScriptSpeechAction>,
    pub(super) notification_permission: crate::renderer_protocol::NotificationPermission,
    /// The service worker that controlled this document when it loaded, as JSON, or empty.
    pub(super) service_worker_controller: String,
    pub(super) pending_notification_actions: Vec<super::types::ScriptNotificationAction>,
    pub(super) pending_protocol_handler_actions: Vec<super::types::ScriptProtocolHandlerAction>,
    pub(super) pending_clipboard_actions: Vec<super::types::ScriptClipboardAction>,
    pub(super) pending_credential_actions: Vec<super::types::ScriptCredentialAction>,
    pub(super) pending_device_actions: Vec<super::types::ScriptDeviceAction>,
    pub(super) pending_file_picker_actions: Vec<super::types::ScriptFilePickerAction>,
    pub(super) pending_selection_actions: Vec<super::types::ScriptSelectionAction>,
    pub(super) pending_permission_actions: Vec<crate::renderer_protocol::PermissionRequest>,
    pub(super) permission_query_count: usize,
    pub(super) pending_geolocation_actions: Vec<super::types::ScriptGeolocationAction>,
    pub(super) pending_media_device_actions: Vec<super::types::ScriptMediaDeviceAction>,
    pub(super) capture: capture::CaptureBindings,
    pub(super) capture_granted: bool,
    pub(super) pending_sensor_actions: Vec<super::types::ScriptSensorAction>,
    pub(super) pending_broadcast_actions: Vec<super::types::ScriptBroadcastAction>,
    pub(super) active_broadcast_channels: HashSet<u64>,
    pub(super) pending_sensor_update: Option<String>,
    pub(super) worker_identifiers: Rc<RefCell<fetches::FetchIdentifiers>>,
    pub(super) pending_worker_actions: Vec<ScriptWorkerAction>,
    pub(super) pending_fullscreen_actions: Vec<ScriptFullscreenAction>,
    pub(super) pending_wake_lock_actions: Vec<ScriptWakeLockAction>,
    pub(super) pending_pointer_lock_actions: Vec<ScriptPointerLockAction>,
    pub(super) pending_media_actions: Vec<ScriptMediaAction>,
    pub(super) pending_graph_audio_actions: Vec<ScriptGraphAudioAction>,
    pub(super) pending_font_actions: Vec<ScriptFontAction>,
    pub(super) font_environment: font_environment::FontEnvironment,
    pub(super) timers: EventLoopScheduler<u32>,
    pub(super) timer_handles: HashMap<u32, TaskHandle>,
    pub(super) animation_frames: animation_frames::AnimationFrames,
    pub(super) idle_callbacks: super::idle_callbacks::IdleCallbacks,
    pub(super) computed_styles: Option<(u64, StyleSet)>,
    pub(super) script_style_changes: style_cache::ScriptStyleChanges,
    pub(super) previous_rules: Option<crate::engine::css::cascade::RetainedRuleCompilation>,
    pub(super) css_animation_revision: u64,
    /// The animation snapshot the page last received.
    pub(super) delivered_animation_snapshot: Option<JsValue>,
    pub(super) inline_transitions: style_cache::inline_transitions::InlineTransitions,
    pub(super) offset_parent_styles: Option<(u64, StyleSet)>,
    /// Latest renderer layout border boxes, exposed through CSSOM View geometry APIs.
    pub(super) layout_geometry: crate::engine::dom::node::NodeMap<NodeId, RectF>,
    /// Boxes whose contents `layout_geometry` leaves out; see `flush_layout_for`.
    pub(super) omitted_contents: Vec<NodeId>,
    pub(super) hit_test_snapshot: crate::engine::layout::HitTestSnapshot,
    pub(super) hit_test_geometry_version: Option<u64>,
    pub(super) layout_fragments: std::sync::Arc<crate::engine::layout::FragmentGeometry>,
    pub(super) scroll_boxes:
        crate::engine::dom::node::NodeMap<NodeId, crate::engine::layout::ScrollBox>,
    pub(super) sticky_offsets: crate::engine::dom::node::NodeMap<NodeId, (f32, f32)>,
    pub(super) geometry_scroll_offset: (f32, f32),
    pub(super) geometry_scroll_dirty: bool,
    pub(super) resize_boxes:
        crate::engine::dom::node::NodeMap<NodeId, crate::engine::layout::ResizeBox>,
    pub(super) resize_observers_pending: bool,
    pub(super) intersection_observers_pending: bool,
    pub(super) intersection_task_pending: bool,
    pub(super) resize_observers_deferred: bool,
    pub(super) layout_geometry_version: u64,
    pub(super) layout_geometry_initialized: bool,
    pub(super) layout_flush: Option<LayoutFlushCallback>,
    pub(super) media_environment: MediaEnvironment,
    pub(super) layout_viewport_width: f32,
    pub(super) layout_viewport_height: f32,
    pub(super) layout_content_height: f32,
    /// The iframe content box in its parent document's layout coordinates.
    pub(super) embedding_rect: Option<RectF>,
    pub(super) frame_embedding: Option<frame_viewport::FrameEmbedding>,
    pub(super) frame_layout: Option<frame_viewport::FrameLayoutService>,
    /// A child document changed since its layout was composed into the parent.
    pub(super) frame_layout_pending: bool,
    pub(super) frame_viewport_dispatched: Option<(f32, f32)>,
    pub(super) quirks_mode: bool,
    pub(super) pending_invalidation: render_invalidation::PendingInvalidation,
    pub(super) pending_layout_invalidation: render_invalidation::PendingInvalidation,
}

impl HostState {
    pub(super) fn new(
        document: NodeRef,
        document_url: &str,
        character_set: &str,
        module_loader: Rc<module_loader::WebModuleLoader>,
    ) -> Self {
        #[cfg(all(test, windows))]
        {
            crate::engine::webgl::unit_test_backend::select();
            breeze_webgpu::select_software_for_tests();
        }
        let inline_transitions = style_cache::inline_transitions::InlineTransitions::new(&document);
        let mut state = Self {
            document,
            named_property_index: Default::default(),
            document_url: document_url.to_string(),
            browsing_context_name: Rc::new(RefCell::new(String::new())),
            about_base_url: None,
            inherited_url: None,
            document_origin: crate::fetch::Origin::parse(document_url)
                .unwrap_or_else(|_| crate::fetch::Origin::opaque()),
            sandbox: Default::default(),
            embedded: false,
            frame_active: None,
            fetch_client: Default::default(),
            policy: Default::default(),
            processed_csp_meta: HashSet::new(),
            pending_policy_updates: Vec::new(),
            api_base_cache: RefCell::new(None),
            document_character_set: character_set.to_string(),
            stylesheet_sources: Vec::new(),
            loaded_css_font_urls: HashSet::new(),
            loaded_web_fonts: Vec::new(),
            #[cfg(windows)]
            canvas_text: None,
            pointer_path: Vec::new(),
            focused_node: None,
            module_loader,
            nodes: HashMap::new(),
            node_ids: HashMap::new(),
            detached_trees: Default::default(),
            documents: Default::default(),
            next_node_id: 1,
            mutation_count: 0,
            unrendered_mutation_count: 0,
            task_mutations: task_mutation_profile::TaskMutationProfile::default(),
            task_started: None,
            performance_clock: Default::default(),
            console: Vec::new(),
            compression_streams: Default::default(),
            audio_decodes: Default::default(),
            audio_codecs: Default::default(),
            video_codecs: Default::default(),
            image_frames: Default::default(),
            media_images: Default::default(),
            element_images: Default::default(),
            webgl: Default::default(),
            webgpu: Default::default(),
            canvas_presentations: Default::default(),
            canvas_poll: Default::default(),
            gpu_canvas_enabled: false,
            gpu_canvas_fallback: false,
            media_recorders: Default::default(),
            text_decoders: Default::default(),
            navigation_url: None,
            navigation_options: Default::default(),
            form_plans: Default::default(),
            user_input_active: false,
            file_picker_activation_consumed: false,
            audio_activated: false,
            audio_activation_notified: false,
            viewport_scroll_y: None,
            history_actions: Vec::new(),
            cookie_header: String::new(),
            cookie_version: 1,
            cookie_updates: Vec::new(),
            local_storage: StorageProjection::default(),
            session_storage: StorageProjection::default(),
            storage_updates: Vec::new(),
            storage_event: None,
            executed: 0,
            script_bytes: Default::default(),
            diagnostics: Vec::new(),
            host_call_profile: super::host_profiling::HostCallProfile::default(),
            host_call_routes: super::host_call::Routes::default(),
            parser_write_session: None,
            document_streams: Default::default(),
            pending_dynamic_scripts: Default::default(),
            next_module_evaluation_id: 1,
            module_jobs: Default::default(),
            pending_module_evaluations: HashMap::new(),
            prepared_script_external: HashMap::new(),
            completed_module_evaluations: Vec::new(),
            document_load: Default::default(),
            fetch_identifiers: Default::default(),
            pending_fetch_actions: Vec::new(),
            beacon_queued_bytes: 0,
            beacon_queued_count: 0,
            #[cfg(windows)]
            peer_connections: Default::default(),
            pending_websocket_actions: Vec::new(),
            pending_database_actions: Vec::new(),
            pending_speech_actions: Vec::new(),
            notification_permission: Default::default(),
            service_worker_controller: String::new(),
            pending_notification_actions: Vec::new(),
            pending_protocol_handler_actions: Vec::new(),
            pending_clipboard_actions: Vec::new(),
            pending_credential_actions: Vec::new(),
            pending_device_actions: Vec::new(),
            pending_file_picker_actions: Vec::new(),
            pending_selection_actions: Vec::new(),
            pending_permission_actions: Vec::new(),
            permission_query_count: 0,
            pending_geolocation_actions: Vec::new(),
            pending_media_device_actions: Vec::new(),
            capture: Default::default(),
            capture_granted: false,
            pending_sensor_actions: Vec::new(),
            pending_broadcast_actions: Vec::new(),
            active_broadcast_channels: HashSet::new(),
            pending_sensor_update: None,
            worker_identifiers: Default::default(),
            pending_worker_actions: Vec::new(),
            pending_fullscreen_actions: Vec::new(),
            pending_wake_lock_actions: Vec::new(),
            pending_pointer_lock_actions: Vec::new(),
            pending_media_actions: Vec::new(),
            pending_graph_audio_actions: Vec::new(),
            audio_renderer: None,
            audio_render_thread_available: false,
            pending_font_actions: Vec::new(),
            font_environment: Default::default(),
            timers: EventLoopScheduler::new(),
            timer_handles: HashMap::new(),
            animation_frames: animation_frames::AnimationFrames::default(),
            idle_callbacks: Default::default(),
            computed_styles: None,
            script_style_changes: Default::default(),
            previous_rules: None,
            css_animation_revision: 1,
            delivered_animation_snapshot: None,
            inline_transitions,
            offset_parent_styles: None,
            layout_geometry: Default::default(),
            omitted_contents: Vec::new(),
            hit_test_snapshot: Default::default(),
            hit_test_geometry_version: None,
            layout_fragments: Default::default(),
            scroll_boxes: Default::default(),
            sticky_offsets: Default::default(),
            geometry_scroll_offset: (0.0, 0.0),
            geometry_scroll_dirty: false,
            resize_boxes: Default::default(),
            resize_observers_pending: false,
            intersection_observers_pending: false,
            intersection_task_pending: false,
            resize_observers_deferred: false,
            layout_geometry_version: 0,
            layout_geometry_initialized: false,
            layout_flush: None,
            media_environment: MediaEnvironment::new(1280.0, 720.0, 1.0, false),
            layout_viewport_width: 1280.0,
            layout_viewport_height: 720.0,
            layout_content_height: 720.0,
            embedding_rect: None,
            frame_embedding: None,
            frame_layout: None,
            frame_layout_pending: true,
            frame_viewport_dispatched: None,
            quirks_mode: false,
            pending_invalidation: render_invalidation::PendingInvalidation::default(),
            pending_layout_invalidation: render_invalidation::PendingInvalidation::default(),
        };
        let document = state.document.clone();
        state.register_document(document, true);
        state
    }

    pub(super) fn id_for(&mut self, node: &NodeRef) -> u32 {
        let node_id = node.id();
        if let Some(id) = self.node_ids.get(&node_id) {
            return *id;
        }
        if self.nodes.len() >= MAX_DOM_NODES {
            self.diagnose(format!(
                "DOM node registry reached the {MAX_DOM_NODES}-node limit"
            ));
            return 0;
        }
        let id = self.next_node_id;
        self.next_node_id = self.next_node_id.saturating_add(1);
        self.node_ids.insert(node_id, id);
        self.nodes.insert(id, node.clone());
        id
    }

    pub(super) fn node(&self, id: u32) -> Option<NodeRef> {
        self.nodes.get(&id).cloned()
    }

    pub(super) fn ensure_node_capacity(&self, additional: usize) -> JsResult<()> {
        if self.nodes.len().saturating_add(additional) <= MAX_DOM_NODES {
            Ok(())
        } else {
            Err(JsNativeError::range()
                .with_message(format!(
                    "DOM node budget of {MAX_DOM_NODES} would be exceeded"
                ))
                .into())
        }
    }

    pub(super) fn resolved_url(&self, reference: &str) -> String {
        resolve_url(&self.script_base_url(), reference).unwrap_or_else(|| reference.to_string())
    }

    pub(super) fn diagnose(&mut self, message: String) {
        if self.diagnostics.len() < 64 {
            self.diagnostics.push(message);
        }
    }

    pub(super) fn append_host_call_diagnostics(&mut self, diagnostics: &mut Vec<String>) {
        diagnostics.extend(self.host_call_profile.take_diagnostics());
    }
}
