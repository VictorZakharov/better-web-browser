//! Applies one renderer event to the tab that owns its session.

use super::*;
use better_web_browser::renderer_process::RendererEvent;
use better_web_browser::renderer_protocol::{
    BroadcastCommand, DocumentId, NavigationCause, NavigationDisposition, RendererFetchRequest,
    StorageMutationRequest,
};
use std::iter::Peekable;

pub(super) struct RendererEventSource<'a> {
    pub(super) tab: TabId,
    pub(super) session: u64,
    pub(super) title: &'a str,
}

pub(super) enum EventOutcome {
    Applied,
    Exited(RendererExit),
    /// The event and everything after it went back to the tab's deferred queue.
    TurnDeferred,
}

impl BrowserState {
    /// Lists every event, so a new one cannot be added without routing it.
    pub(super) unsafe fn apply_renderer_event(
        &mut self,
        source: &RendererEventSource<'_>,
        event: RendererEvent,
        events: &mut Peekable<impl Iterator<Item = RendererEvent>>,
    ) -> EventOutcome {
        let id = source.tab;
        match event {
            RendererEvent::StorageMutation(request) => {
                return self.apply_storage_event(source, request, events);
            }
            RendererEvent::BroadcastCommand(command) => {
                return self.apply_broadcast_event(source, command, events);
            }
            RendererEvent::Exited(renderer_exit) => {
                self.record_renderer_exit(id, &renderer_exit);
                return EventOutcome::Exited(renderer_exit);
            }
            RendererEvent::Diagnostic { .. }
            | RendererEvent::Unresponsive
            | RendererEvent::DocumentFailed { .. } => self.apply_health_event(source, event),
            RendererEvent::FetchBatch { .. }
            | RendererEvent::FetchAbort { .. }
            | RendererEvent::WebSocketCommand(_)
            | RendererEvent::DatabaseCommand(_)
            | RendererEvent::WorkerServiceRequest(_)
            | RendererEvent::PeerSocketCommand(_)
            | RendererEvent::CookieMutation(_)
            | RendererEvent::PolicyMutation(_) => self.apply_network_event(id, event),
            RendererEvent::NotificationRequest(_)
            | RendererEvent::ProtocolHandlerRequest(_)
            | RendererEvent::PermissionRequest(_)
            | RendererEvent::ClipboardRequest(_)
            | RendererEvent::CredentialRequest(_)
            | RendererEvent::FilePickerRequest(_)
            | RendererEvent::WakeLockRequested(_) => self.apply_consent_event(id, event),
            RendererEvent::SpeechRequest(_)
            | RendererEvent::GeolocationRequest(_)
            | RendererEvent::MediaDeviceRequest(_)
            | RendererEvent::MediaCaptureRequest(_)
            | RendererEvent::SensorRequest(_)
            | RendererEvent::DeviceRequest(_) => self.apply_device_event(id, event),
            RendererEvent::TextSelectionUpdate(_)
            | RendererEvent::PointerCursor(_)
            | RendererEvent::ScrollCompleted { .. }
            | RendererEvent::FullscreenRequested(_)
            | RendererEvent::PointerLockRequested(_) => self.apply_input_event(id, event),
            RendererEvent::Presentation(_)
            | RendererEvent::VideoFrame(_)
            | RendererEvent::RuntimeUpdate(_)
            | RendererEvent::NavigationRequested { .. } => self.apply_document_event(id, event),
        }
        EventOutcome::Applied
    }

    unsafe fn apply_health_event(
        &mut self,
        source: &RendererEventSource<'_>,
        event: RendererEvent,
    ) {
        let id = source.tab;
        match event {
            RendererEvent::Diagnostic { code, text } => {
                if let Some(tab) = self.tabs.get_mut(id) {
                    tab.incidents
                        .record("renderer", format!("diagnostic {code}: {text}"));
                }
                self.update_renderer_status(id, source.title, |status| {
                    status.last_diagnostic = Some(format!("{code}: {text}"));
                });
            }
            RendererEvent::Unresponsive => {
                if let Some(tab) = self.tabs.get_mut(id) {
                    tab.incidents.record("renderer", "became unresponsive");
                }
                self.update_renderer_status(id, source.title, |status| {
                    status.phase = RendererLifecyclePhase::Unresponsive;
                });
            }
            RendererEvent::DocumentFailed { document, detail } => {
                let current = self
                    .tabs
                    .get_mut(id)
                    .is_some_and(|tab| tab.navigation.owns_document(document));
                if current {
                    self.abandon_pointer_lock_owned_by(id);
                    self.abandon_page_fullscreen_owned_by(id);
                    self.contain_page_engine_failure(id, detail);
                }
            }
            _ => unreachable!("not a renderer health event"),
        }
    }

    unsafe fn apply_network_event(&mut self, id: TabId, event: RendererEvent) {
        match event {
            RendererEvent::FetchBatch { document, requests } => {
                if let Some(tab) = self.tabs.get_mut(id) {
                    tab.incidents.fetch_batches = tab.incidents.fetch_batches.saturating_add(1);
                    tab.incidents.record(
                        "fetch",
                        format!(
                            "batch for document {}: {} requests",
                            document.get(),
                            requests.len()
                        ),
                    );
                }
                self.begin_renderer_fetch_batch(id, document, requests);
            }
            RendererEvent::FetchAbort {
                document,
                request_id,
            } => {
                if let Some(tab) = self.tabs.get_mut(id)
                    && tab.navigation.owns_document(document)
                {
                    tab.renderer_fetches.abort(document, request_id);
                }
            }
            RendererEvent::WebSocketCommand(command) => {
                self.handle_websocket_command(id, command);
            }
            RendererEvent::DatabaseCommand(command) => {
                self.handle_database_command(id, command);
            }
            RendererEvent::WorkerServiceRequest(request) => {
                self.handle_worker_service_request(id, request);
            }
            RendererEvent::PeerSocketCommand(command) => {
                self.handle_peer_socket_command(id, command);
            }
            RendererEvent::CookieMutation(mutation) => {
                self.apply_or_contain(id, |state| state.apply_renderer_cookie_mutation(mutation));
            }
            RendererEvent::PolicyMutation(mutation) => {
                self.apply_or_contain(id, |state| {
                    state.renderer_fetches.append_meta_policy(mutation)
                });
            }
            _ => unreachable!("not a network event"),
        }
    }

    unsafe fn apply_consent_event(&mut self, id: TabId, event: RendererEvent) {
        match event {
            RendererEvent::NotificationRequest(request) => {
                self.handle_notification_request(id, request);
            }
            RendererEvent::ProtocolHandlerRequest(request) => {
                self.handle_protocol_handler_request(id, request);
            }
            RendererEvent::PermissionRequest(request) => {
                self.handle_permission_request(id, request);
            }
            RendererEvent::ClipboardRequest(request) => {
                self.handle_clipboard_request(id, request);
            }
            RendererEvent::CredentialRequest(request) => {
                self.handle_credential_request(id, request);
            }
            RendererEvent::FilePickerRequest(request) => {
                self.handle_file_picker_request(id, request);
            }
            RendererEvent::WakeLockRequested(request) => {
                self.handle_wake_lock_request(id, request);
            }
            _ => unreachable!("not a user-consent event"),
        }
    }

    unsafe fn apply_device_event(&mut self, id: TabId, event: RendererEvent) {
        match event {
            RendererEvent::SpeechRequest(request) => {
                self.handle_speech_request(id, request);
            }
            RendererEvent::GeolocationRequest(request) => {
                self.handle_geolocation_request(id, request);
            }
            RendererEvent::MediaDeviceRequest(request) => {
                self.handle_media_device_request(id, request);
            }
            RendererEvent::MediaCaptureRequest(request) => {
                self.handle_media_capture_request(id, request);
            }
            RendererEvent::SensorRequest(request) => {
                self.handle_sensor_request(id, request);
            }
            RendererEvent::DeviceRequest(request) => {
                self.handle_device_request(id, request);
            }
            _ => unreachable!("not a device event"),
        }
    }

    unsafe fn apply_input_event(&mut self, id: TabId, event: RendererEvent) {
        match event {
            RendererEvent::TextSelectionUpdate(update) => {
                self.process_for_tab(id, |state| state.apply_text_selection_update(update));
            }
            RendererEvent::PointerCursor(result) => {
                self.process_for_tab(id, |state| state.apply_renderer_pointer_cursor(result));
            }
            RendererEvent::ScrollCompleted { document, sequence } => {
                if let Some(tab) = self.tabs.get_mut(id) {
                    tab.pending_renderer_inputs
                        .acknowledge_scroll(document, sequence);
                }
                self.flush_renderer_inputs_for(id);
            }
            RendererEvent::FullscreenRequested(request) => {
                self.handle_fullscreen_request(id, request);
            }
            RendererEvent::PointerLockRequested(request) => {
                self.handle_pointer_lock_request(id, request);
            }
            _ => unreachable!("not an input event"),
        }
    }

    unsafe fn apply_document_event(&mut self, id: TabId, event: RendererEvent) {
        match event {
            RendererEvent::Presentation(presentation) => {
                self.process_for_tab(id, |state| {
                    state.activate_renderer_presentation(*presentation)
                });
            }
            RendererEvent::VideoFrame(update) => {
                self.process_for_tab(id, |state| state.activate_video_frame(*update));
            }
            RendererEvent::RuntimeUpdate(update) => {
                self.process_for_tab(id, |state| state.complete_renderer_runtime_update(*update));
            }
            RendererEvent::NavigationRequested {
                document,
                url,
                disposition,
                cause,
            } => {
                if let Some(tab) = self.tabs.get_mut(id) {
                    tab.incidents
                        .record("renderer-nav", format!("{cause:?}/{disposition:?}: {url}"));
                }
                self.process_for_tab(id, |state| {
                    if state.navigation.owns_document(document) {
                        state.follow_renderer_navigation(url, disposition, cause);
                    }
                });
            }
            _ => unreachable!("not a document event"),
        }
    }

    unsafe fn follow_renderer_navigation(
        &mut self,
        url: String,
        disposition: NavigationDisposition,
        cause: NavigationCause,
    ) {
        let url = self.renderer_fetches.page_navigation_url(&url);
        match disposition {
            NavigationDisposition::CurrentTab if cause == NavigationCause::UserActivation => {
                self.begin_document_navigation(url, browser_navigation::HistoryMode::Push)
            }
            NavigationDisposition::CurrentTab if self.allow_script_navigation(&url) => {
                self.begin_document_navigation(url, browser_navigation::HistoryMode::Script)
            }
            NavigationDisposition::NewForegroundTab => self.open_url_in_new_tab(url, true),
            NavigationDisposition::NewBackgroundTab => self.open_url_in_new_tab(url, false),
            NavigationDisposition::CurrentTab => {}
        }
    }

    /// Runs `apply` for the tab's page and stops the page engine if it reports an error.
    unsafe fn apply_or_contain(
        &mut self,
        id: TabId,
        apply: impl FnOnce(&mut BrowserState) -> Result<(), String>,
    ) {
        let mut applied = Ok(());
        self.process_for_tab(id, |state| applied = apply(state));
        if let Err(error) = applied {
            self.contain_page_engine_failure(id, error);
        }
    }

    unsafe fn apply_storage_event(
        &mut self,
        source: &RendererEventSource<'_>,
        request: StorageMutationRequest,
        events: &mut Peekable<impl Iterator<Item = RendererEvent>>,
    ) -> EventOutcome {
        let id = source.tab;
        // Only combine adjacent intents in this bounded UI turn. Navigation,
        // presentation, and other-area events remain ordering barriers.
        let requests = super::event_batch::storage_transaction(request, events);
        let mut applied = Ok(true);
        self.process_for_tab(id, |state| {
            applied = state.apply_renderer_storage_mutations(&requests);
        });
        match applied {
            Ok(false) => {
                self.defer_renderer_event_turn(
                    id,
                    source.session,
                    requests
                        .into_iter()
                        .map(RendererEvent::StorageMutation)
                        .chain(events),
                );
                return EventOutcome::TurnDeferred;
            }
            Err(error) => self.contain_page_engine_failure(id, error),
            Ok(true) => {}
        }
        EventOutcome::Applied
    }

    unsafe fn apply_broadcast_event(
        &mut self,
        source: &RendererEventSource<'_>,
        command: BroadcastCommand,
        events: &mut Peekable<impl Iterator<Item = RendererEvent>>,
    ) -> EventOutcome {
        let id = source.tab;
        let mut applied = Ok(true);
        self.process_for_tab(id, |state| {
            applied = state.apply_broadcast_command(command.clone());
        });
        match applied {
            Ok(false) => {
                self.defer_renderer_event_turn(
                    id,
                    source.session,
                    std::iter::once(RendererEvent::BroadcastCommand(command)).chain(events),
                );
                return EventOutcome::TurnDeferred;
            }
            Err(error) => self.contain_page_engine_failure(id, error),
            Ok(true) => {}
        }
        EventOutcome::Applied
    }

    unsafe fn record_renderer_exit(&mut self, id: TabId, renderer_exit: &RendererExit) {
        self.abandon_pointer_lock_owned_by(id);
        self.abandon_page_fullscreen_owned_by(id);
        if let Some(tab) = self.tabs.get_mut(id) {
            tab.incidents.record(
                "renderer",
                format!(
                    "process {} exited {:#x}: {:?}",
                    renderer_exit.process_id, renderer_exit.code, renderer_exit.reason
                ),
            );
        }
    }

    unsafe fn begin_renderer_fetch_batch(
        &mut self,
        id: TabId,
        document: DocumentId,
        requests: Vec<RendererFetchRequest>,
    ) {
        let context = self.tabs.get_mut(id).and_then(|tab| {
            tab.navigation
                .owns_document(document)
                .then(|| {
                    tab.renderer_session.as_ref().map(|session| {
                        (
                            tab.reader_url.clone(),
                            tab.document_fetch.signal(),
                            session.fetch_response_sink(document),
                            tab.renderer_fetches.clone(),
                        )
                    })
                })
                .flatten()
        });
        let Some((document_url, signal, sink, registry)) = context else {
            return;
        };
        let result = renderer_fetch::spawn_fetch_batch(renderer_fetch::RendererFetchBatch {
            tab_id: id,
            document,
            document_url,
            requests,
            client: Arc::clone(&self.http_client),
            signal,
            registry,
            sink,
            tab_router: self.app.tab_router.clone(),
            services: self.app.worker_services.clone(),
        });
        if let Err(error) = result {
            self.contain_page_engine_failure(id, error);
        }
    }
}
