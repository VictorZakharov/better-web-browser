//! Initial document decoding, speculative loading, script startup, and first presentation.

use super::*;
use crate::engine::dom::incremental::ParserStep;

impl DocumentRuntime {
    pub(in crate::renderer_process::child) fn load(
        start: DocumentStart,
        state: DocumentState,
        body: Vec<u8>,
        connection: &mut ChildConnection,
        text: RendererTextSystem,
    ) -> Result<LoadResult, String> {
        let parse_started = Instant::now();
        let decoded = crate::winhttp::decode_document(
            &body,
            (!start.content_type.is_empty()).then_some(start.content_type.as_str()),
        );
        Self::load_source(start, state, decoded, None, connection, text, parse_started)
    }

    pub(super) fn load_source(
        mut start: DocumentStart,
        state: DocumentState,
        mut decoded: crate::winhttp::DecodedText,
        mut navigation: Option<navigation::StreamingInput>,
        connection: &mut ChildConnection,
        mut text: RendererTextSystem,
        parse_started: Instant,
    ) -> Result<LoadResult, String> {
        crate::engine::css::selector_match::visited::record_top_level_navigation(&start.url);
        let (first_paint, deferred) = speculative_preloads(&decoded.text, &start.url);
        let (pending_first_paint, pending_deferred) =
            start_resource_preloads(connection, start.document, first_paint, deferred)?;
        let html_parse_started = Instant::now();
        let parser = first_parse(&mut decoded, &mut navigation)?;
        let parsed = ParsedDocument::new(parser, navigation, &decoded, &start);
        let html_parse_time = html_parse_started.elapsed();
        if let Some(url) = parsed.page.immediate_refresh_url() {
            for pending in [pending_first_paint, pending_deferred]
                .into_iter()
                .flatten()
            {
                discard_resource_preloads(connection, pending)?;
            }
            return Ok(LoadResult::Navigate(url, Box::new(text)));
        }

        text.set_dpi(start.viewport.dpi);
        let accessibility_enabled = connection.accessibility_enabled();
        let mut runtime = Self::from_parsed(
            &mut start,
            parsed,
            text,
            pending_deferred,
            accessibility_enabled,
        );
        runtime.record_parser_stylesheets(&[]);

        let resource_started = Instant::now();
        runtime
            .pending_resource_preloads
            .extend(pending_first_paint);
        runtime.start_presentational_preloads(connection)?;
        runtime.sync_script_layout_page();
        let resource_processing_time = resource_started.elapsed();

        let script_started = Instant::now();
        let script_fetch_time = Duration::ZERO;
        let Some(mut outcome) = runtime.run_initial_scripts(start, state, connection)? else {
            return runtime.restart_encoding(connection);
        };

        let script_time = script_started.elapsed();
        let (style, style_time, layout_time) = runtime.first_layout(&mut outcome, connection)?;
        let report = runtime.finish_load_report(PageLoadReport {
            parse_micros: micros(parse_started.elapsed()),
            html_parse_micros: micros(html_parse_time),
            resource_processing_micros: micros(resource_processing_time),
            script_micros: micros(script_time),
            script_fetch_micros: micros(script_fetch_time),
            style_micros: micros(style_time),
            layout_micros: micros(layout_time),
            ..PageLoadReport::default()
        });
        let presentation = runtime.presentation(outcome, style, report, connection, None)?;
        Ok(LoadResult::Ready(Box::new(runtime), presentation))
    }

    fn from_parsed(
        start: &mut DocumentStart,
        parsed: ParsedDocument,
        text: RendererTextSystem,
        deferred: Option<PendingResourceFetch>,
        accessibility_enabled: bool,
    ) -> Self {
        let text = Rc::new(RefCell::new(text));
        let script_layout_page = Rc::new(RefCell::new(parsed.page.layout_snapshot()));
        let script_layout_viewport = Rc::new(Cell::new(start.viewport));
        let mut parser_scripts = parser_scripts::ParserScripts::default();
        parser_scripts.set_parsing(parsed.parser.is_some());
        Self {
            id: start.document,
            status: start.status,
            page: parsed.page,
            reader: parsed.reader,
            script_runtime: None,
            viewport: start.viewport,
            overflow_guess: Default::default(),
            text,
            script_layout_page,
            script_layout_viewport,
            layout: Default::default(),
            frame_paint: Vec::new(),
            loaded_resources: HashSet::new(),
            preload_cache: HashMap::new(),
            preload_cache_bytes: 0,
            resource_budget: PAGE_RESOURCE_BUDGET,
            pending_fetches: Vec::new(),
            pending_websockets: Vec::new(),
            pending_databases: Vec::new(),
            pending_speech_requests: Vec::new(),
            pending_notification_requests: Vec::new(),
            pending_protocol_handler_requests: Vec::new(),
            pending_permission_requests: Vec::new(),
            pending_geolocation_requests: Vec::new(),
            pending_media_device_requests: Vec::new(),
            pending_sensor_requests: Vec::new(),
            pending_clipboard_requests: Vec::new(),
            pending_credential_requests: Vec::new(),
            pending_device_requests: Vec::new(),
            file_pickers: HashMap::new(),
            active_script_fetches: HashMap::new(),
            pending_worker_actions: Vec::new(),
            deferred_network_load: PageLoadReport::default(),
            workers: RendererWorkers::new(!start.diagnostic_selectors.is_empty()),
            parser_scripts,
            navigation: parsed.navigation,
            parser: parsed.parser,
            pending_dynamic_script_fetch: Vec::new(),
            pending_resource_preloads: deferred.into_iter().collect(),
            decoded_images: HashMap::new(),
            resource_render_pending: false,
            resource_event_pending: false,
            resource_style_refresh_pending: false,
            resource_non_style_render_pending: false,
            lifecycle: crate::renderer_protocol::DocumentLifecycle::Active,
            accessibility: RendererAccessibility::new(accessibility_enabled),
            accessibility_selection: None,
            accessibility_values: HashMap::new(),
            focused_node: None,
            pointer_down: [None; 3],
            scroll_drag: None,
            scriptless_pointer_path: Vec::new(),
            last_input_sequence: 0,
            native_text_generation: 0,
            last_acknowledged_revision: 0,
            revision: 0,
            sent_images: HashSet::new(),
            withheld_images: HashSet::new(),
            last_served_image_key: None,
            image_budget_warning_sent: false,
            diagnostic_selectors: std::mem::take(&mut start.diagnostic_selectors),
            prefers_dark_color_scheme: start.prefers_dark_color_scheme,
            media: None,
            media_captions: HashMap::new(),
            media_activation: Default::default(),
            media_failure: None,
            pending_media_action: None,
            graph_audio_stream: None,
            graph_audio_last_stream_id: 0,
            graph_audio_admitted_frames: 0,
            graph_audio_health_reported: None,
            pending_graph_audio_chunk: None,
            pending_graph_audio_start: None,
            pending_graph_audio_close: None,
            pending_async_outcome: ScriptOutcome::default(),
            resource_events: Default::default(),
            geometry_observers_pending: false,
            pending_viewport_scroll_event: false,
            resize_observers_pending: false,
            rendering: Default::default(),
            color_paint: Default::default(),
        }
    }

    /// Runs what the document's scripts do before its first layout. `None` means that the
    /// encoding must restart.
    fn run_initial_scripts(
        &mut self,
        start: DocumentStart,
        state: DocumentState,
        connection: &mut ChildConnection,
    ) -> Result<Option<ScriptOutcome>, String> {
        let Some(mut outcome) = self.start_scripts(start, state, connection)? else {
            return Ok(None);
        };
        self.admit_initial_outcome(&mut outcome, connection)?;
        Ok(Some(outcome))
    }

    /// Creates the script realm of a document that is still being parsed, and runs its parser.
    fn start_scripts(
        &mut self,
        start: DocumentStart,
        state: DocumentState,
        connection: &mut ChildConnection,
    ) -> Result<Option<ScriptOutcome>, String> {
        if self.parser.is_none() {
            return Ok(Some(ScriptOutcome::default()));
        }
        let policy = std::sync::Arc::new(
            crate::fetch::csp::PolicyContainer::from_serialized_policies(
                &start.url,
                &start.csp_policies,
            )
            .map_err(|error| error.to_string())?,
        );
        let (mut script_runtime, mut outcome) = self
            .page
            .start_parser_runtime(
                policy,
                state.cookie_version,
                &state.cookie_header,
                state.local_storage,
                state.session_storage,
                start.notification_permission,
                start.service_worker_controller,
                !self.diagnostic_selectors.is_empty(),
                self.script_layout_flush_callback(),
            )
            .map_err(|error| error.to_string())?;
        script_runtime.set_frame_layout_service(self.script_frame_layout_service());
        script_runtime.enable_audio_render_thread();
        if let Some(state) = self
            .navigation
            .as_mut()
            .and_then(|input| input.script_state.take())
        {
            script_runtime.restore_restart_state(state);
        }
        script_runtime.set_history_metrics(
            start.history_length,
            start.history_index,
            start.history_state.as_deref(),
            start.scroll_restoration,
        )?;
        self.script_runtime = Some(script_runtime);
        self.script_runtime
            .as_mut()
            .unwrap()
            .set_rendering_environment(start.viewport.refresh_rate, true);
        self.dispatch_initial_media_selections()?;
        self.advance_parser(connection, &mut outcome)?;
        if self.encoding_restart_pending() {
            connection.send_state_mutations(self.id, self.last_input_sequence, &mut outcome)?;
            return Ok(None);
        }
        Ok(Some(outcome))
    }

    fn admit_initial_outcome(
        &mut self,
        outcome: &mut ScriptOutcome,
        connection: &mut ChildConnection,
    ) -> Result<(), String> {
        connection.send_network_state_updates(self.id, outcome)?;
        self.start_dynamic_script_fetches(connection)?;
        self.flush_pending_resource_events()?;
        merge_outcome(
            outcome,
            std::mem::take(&mut self.pending_async_outcome),
            self.page.dom.document.id(),
        );
        self.apply_media_actions(outcome, connection)?;
        self.apply_graph_audio_actions(outcome, connection)?;
        self.apply_font_actions(outcome);
        self.pending_fetches = std::mem::take(&mut outcome.fetch_actions);
        self.pending_websockets = std::mem::take(&mut outcome.websocket_actions);
        self.pending_databases = std::mem::take(&mut outcome.database_actions);
        self.pending_speech_requests = std::mem::take(&mut outcome.speech_actions);
        self.pending_notification_requests = std::mem::take(&mut outcome.notification_actions);
        self.pending_protocol_handler_requests =
            std::mem::take(&mut outcome.protocol_handler_actions);
        self.pending_permission_requests = std::mem::take(&mut outcome.permission_actions);
        self.pending_geolocation_requests = std::mem::take(&mut outcome.geolocation_actions);
        self.pending_media_device_requests = std::mem::take(&mut outcome.media_device_actions);
        self.pending_sensor_requests = std::mem::take(&mut outcome.sensor_actions);
        self.pending_clipboard_requests = std::mem::take(&mut outcome.clipboard_actions);
        self.pending_credential_requests = std::mem::take(&mut outcome.credential_actions);
        self.pending_device_requests = std::mem::take(&mut outcome.device_actions);
        self.pending_worker_actions = std::mem::take(&mut outcome.worker_actions);
        connection.send_network_state_updates(self.id, outcome)?;
        self.start_pending_survivable_fetches(connection)?;
        connection.send_state_mutations(self.id, self.last_input_sequence, outcome)
    }

    /// Returns the style statistics and the time spent on style and on layout.
    fn first_layout(
        &mut self,
        outcome: &mut ScriptOutcome,
        connection: &mut ChildConnection,
    ) -> Result<(StyleRefreshStats, Duration, Duration), String> {
        let style_started = Instant::now();
        let mut style = self
            .page
            .refresh_resources_for_viewport(self.viewport.style_width, self.viewport.height);
        self.start_presentational_preloads(connection)?;
        let style_time = style_started.elapsed();
        self.text.borrow_mut().register_web_fonts(&self.page.fonts);
        let layout_started = Instant::now();
        self.rebuild_layout();
        // The initial realm is created before the first layout checkpoint. Publish the actual
        // viewport after that checkpoint just as the resize path does, so scripts that installed
        // responsive layout handlers during startup can replace provisional zero-size geometry.
        let mut viewport_outcome = self
            .dispatch_user_input(crate::engine::UserInputEvent::Viewport {
                width: self.viewport.style_width,
                height: self.viewport.height,
                layout_width: self.viewport.width,
                layout_height: self.viewport.height,
                scale: self.viewport.dpi as f32 / 96.0,
            })?
            .outcome;
        let viewport_render_requested = viewport_outcome.render_requested;
        self.admit_user_input_outcome(&mut viewport_outcome, connection)?;
        if viewport_render_requested {
            style = self.page.refresh_resources_after_invalidation_for_viewport(
                self.viewport.style_width,
                self.viewport.height,
                &viewport_outcome.invalidation,
            );
            self.rebuild_layout();
        }
        merge_outcome(outcome, viewport_outcome, self.page.dom.document.id());
        Ok((style, style_time, layout_started.elapsed()))
    }
}

struct ParsedDocument {
    page: Page,
    reader: crate::document::Document,
    /// Absent when the first step already ended the document.
    parser: Option<parsing::DocumentParser>,
    navigation: Option<navigation::StreamingInput>,
}

impl ParsedDocument {
    fn new(
        parser: parsing::DocumentParser,
        navigation: Option<navigation::StreamingInput>,
        decoded: &crate::winhttp::DecodedText,
        start: &DocumentStart,
    ) -> Self {
        let parser_active = !matches!(parser.next, Some(ParserStep::End));
        let reader = crate::document::parse_html(&decoded.text, &start.url);
        let mut page = Page::from_dom(parser.parser.dom().clone(), &start.url);
        page.enable_inline_svg_viewports();
        page.scripts.clear();
        page.hide_scripted_noscript();
        page.character_set = decoded.encoding.to_string();
        page.set_media_environment(MediaEnvironment::new(
            start.viewport.style_width,
            start.viewport.height,
            start.viewport.dpi as f32 / 96.0,
            start.prefers_dark_color_scheme,
        ));
        page.set_layout_viewport(start.viewport.width, start.viewport.height);
        page.set_resource_profiling(!start.diagnostic_selectors.is_empty());
        Self {
            page,
            reader,
            parser: parser_active.then_some(parser),
            navigation,
        }
    }
}

/// Parses to the first step, adopting an encoding that the document declares before it.
fn first_parse(
    decoded: &mut crate::winhttp::DecodedText,
    navigation: &mut Option<navigation::StreamingInput>,
) -> Result<parsing::DocumentParser, String> {
    let mut parser = navigation::make_parser(&decoded.text, navigation.as_ref())?;
    loop {
        let step = parser.advance();
        let ParserStep::Encoding(label) = &step else {
            return Ok(parsing::DocumentParser {
                parser,
                next: Some(step),
            });
        };
        if let Some(input) = navigation.as_mut()
            && let Some(replay) = input.decoder.change_encoding(label)
        {
            *decoded = replay;
            input.source.clone_from(&decoded.text);
            parser = navigation::make_parser(&decoded.text, Some(input))?;
        }
    }
}

// The HTML Standard permits speculative parsing to start eligible fetches while the
// authoritative parser continues. Bytes are cached, but execution is admitted only when
// that parser reaches the actual element. A speculative response cannot prepare a script:
// https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing
// A future meta CSP cannot be enforced retroactively against speculative requests.
// `http-equiv` is an attribute name (character references cannot hide it); this
// conservative scan may also defer speculation for other pragmas, but never misses
// a meta CSP that the authoritative parser could recognize.
fn speculative_preloads(html: &str, url: &str) -> (Vec<PageResource>, Vec<PageResource>) {
    if !may_speculate_before_parsing(html) {
        return Default::default();
    }
    let preloads = crate::engine::page::discover_script_preloads(html, url);
    (preloads.first_paint, preloads.deferred)
}

fn may_speculate_before_parsing(html: &str) -> bool {
    !html
        .as_bytes()
        .windows(b"http-equiv".len())
        .any(|window| window.eq_ignore_ascii_case(b"http-equiv"))
}

#[cfg(test)]
mod csp_preload_tests {
    use super::may_speculate_before_parsing;

    #[test]
    fn meta_pragma_candidates_defer_speculative_requests_until_parser_policy() {
        assert!(!may_speculate_before_parsing(
            "<meta HTTP-EQUIV='Content-Security-Policy' content=\"default-src 'none'\">\
             <script src='https://cdn.test/app.js'></script>"
        ));
        assert!(may_speculate_before_parsing(
            "<script src='https://cdn.test/app.js'></script>"
        ));
    }
}
