//! Initial document state and isolated-renderer submission.
use super::*;
use better_web_browser::renderer_process::RendererSession;
use better_web_browser::renderer_protocol::DocumentId;
use better_web_browser::storage::StorageSubscription;

impl BrowserState {
    pub(super) unsafe fn submit_pending_renderer_document(&mut self) {
        let Some(mut page) = self.navigation.page_for_submission() else {
            return;
        };
        if self.renderer_session.is_none() {
            self.start_renderer_for(self.id);
            return;
        }
        let (document, body_length) = match self.admit_document(&page) {
            Ok(admitted) => admitted,
            Err(error) => {
                self.navigation.fail();
                self.set_status(&error);
                return;
            }
        };
        let Some(session) = self.renderer_session.as_ref() else {
            return;
        };
        let start = self.document_start(session, document, &mut page, body_length);
        let (state, storage_subscription) = match self.document_state(&page.final_url) {
            Ok(state) => state,
            Err(error) => {
                self.navigation.fail();
                self.set_status(&format!("Could not prepare document state: {error}"));
                return;
            }
        };
        let redirected = page.redirected;
        let metrics = RendererLoadMetrics {
            final_url: page.final_url,
            status: page.status,
            bytes: page.bytes,
            network_time: page.network_time,
        };
        let submission = if let Some(stream) = page.stream {
            session.load_streaming_document(start, state, stream)
        } else {
            session.load_document(start, state, page.body)
        };
        match submission {
            Ok(()) => {
                self.watch_storage_events(self.id, session, &storage_subscription);
                self.storage_subscription = Some((document, storage_subscription));
                if self.navigation.document_submitted(document, Instant::now()) {
                    self.await_first_presentation(document, metrics, redirected, body_length);
                }
            }
            Err(error) => {
                self.navigation.fail();
                self.contain_page_engine_failure(
                    self.id,
                    format!("could not transfer the document to its renderer: {error}"),
                );
            }
        }
    }

    /// Allocates the document and installs its policy.
    fn admit_document(&mut self, page: &LoadedPage) -> Result<(DocumentId, u32), String> {
        let document = self
            .navigation
            .document_id()
            .map_err(|error| format!("Renderer document rejected: {error}"))?;
        self.renderer_fetches
            .install_root(
                document,
                &page.final_url,
                Arc::clone(&page.policy),
                page.screen_wake_lock_allowed,
            )
            .map_err(|error| format!("Could not install document policy: {error}"))?;
        let body_length = u32::try_from(page.body.len())
            .map_err(|_| "Renderer document exceeded the IPC byte limit".to_owned())?;
        Ok((document, body_length))
    }

    unsafe fn document_start(
        &self,
        session: &RendererSession,
        document: DocumentId,
        page: &mut LoadedPage,
        body_length: u32,
    ) -> DocumentStart {
        let service_worker_controller = self.app.worker_services.document_created(
            self.id,
            document,
            &page.final_url,
            session.worker_service_sink(document),
        );
        DocumentStart {
            service_worker_controller,
            notification_permission: self
                .app
                .notifications
                .borrow()
                .permission_for_url(&page.final_url),
            document,
            url: page.final_url.clone(),
            status: page.status,
            content_type: std::mem::take(&mut page.content_type),
            csp_policies: page
                .policy
                .serialized_policies()
                .map(str::to_owned)
                .collect(),
            diagnostic_selectors: self
                .benchmark
                .as_ref()
                .map(|benchmark| benchmark.diagnostic_selectors.clone())
                .unwrap_or_default(),
            body_length,
            history_length: self.history.len() as u32,
            history_index: self.history_index as u32,
            history_state: history_state_for_response(
                self.history.get(self.history_index),
                &page.final_url,
                page.redirected,
            ),
            scroll_restoration: self.history[self.history_index].scroll_restoration,
            viewport: self.renderer_viewport(),
            prefers_dark_color_scheme: self.app.prefers_dark_color_scheme.get(),
        }
    }

    fn document_state(&self, url: &str) -> Result<(DocumentState, StorageSubscription), String> {
        let cookie = self.http_client.document_cookie_snapshot(url);
        let local = self.app.storage_coordinator.subscribe(url);
        let session = self.session_storage.snapshot(url);
        let cookie = cookie?;
        let (local_storage, subscription) = local.map_err(|error| error.to_string())?;
        let session_storage = session.map_err(|error| error.to_string())?;
        Ok((
            DocumentState {
                cookie_version: cookie.version,
                cookie_header: cookie.header,
                local_storage,
                session_storage,
            },
            subscription,
        ))
    }

    unsafe fn await_first_presentation(
        &mut self,
        document: DocumentId,
        metrics: RendererLoadMetrics,
        redirected: bool,
        body_length: u32,
    ) {
        // Commit the response URL to the entry that initiated this document before
        // parser scripts can report pushState updates. First paint is not a safe
        // commit point: runtime updates may arrive ahead of the first presentation.
        self.commit_history_document(&metrics.final_url, redirected, document);
        if redirected {
            self.pending_history_scroll_y = None;
        }
        self.reader_url.clone_from(&metrics.final_url);
        self.renderer_input_sequence = 0;
        self.wheel_gesture = Default::default();
        self.native_text_generation = 0;
        self.suppress_page_control_edit = false;
        self.pointer_cursor_request = None;
        self.pointer_cursor = better_web_browser::renderer_protocol::PointerCursor::Default;
        self.renderer_input_poll_budget = 0;
        self.pending_renderer_inputs.clear();
        self.pending_text_selections.clear();
        self.renderer_revision = 0;
        self.renderer_load_metrics = Some(metrics);
        self.renderer_next_timer = None;
        self.renderer_runtime_clock = Some(Instant::now());
        self.renderer_clock_pending = false;
        self.renderer_work_pending = true;
        self.record_renderer_submission(document, body_length);
        self.status_text = "Rendering in the isolated page process …".into();
        if !self.processing_background_tab {
            self.set_status("Rendering in the isolated page process …");
        } else {
            self.route_renderer_lifecycle(
                better_web_browser::renderer_protocol::DocumentLifecycle::Hidden,
            );
        }
    }
}

fn history_state_for_response(
    entry: Option<&super::super::tab_state::HistoryEntry>,
    response_url: &str,
    redirected: bool,
) -> Option<String> {
    entry
        .filter(|entry| !redirected && entry.url == response_url)
        .and_then(|entry| entry.state.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows_app::tab_state::HistoryEntry;

    #[test]
    fn redirect_does_not_seed_prior_entry_state_into_new_origin() {
        let mut entry = HistoryEntry::new("https://first.example/entry".into());
        entry.state = Some("secret state".into());
        assert_eq!(
            history_state_for_response(Some(&entry), "https://second.example/destination", true),
            None
        );
        assert_eq!(
            history_state_for_response(Some(&entry), "https://first.example/entry", false),
            Some("secret state".into())
        );
        // A chain can redirect away and back, leaving the same final URL. It still
        // creates a new response and must not inherit the old entry's classic state.
        assert_eq!(
            history_state_for_response(Some(&entry), "https://first.example/entry", true),
            None
        );
    }
}
