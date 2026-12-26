//! Omnibox navigation, history traversal, and network-load dispatch.

use super::tabs::TabId;
use super::*;
mod fetch;
mod history;
mod page_load;
mod submission;
use better_web_browser::fetch::{FetchController, Origin};
use better_web_browser::navigation::request::FormPost;
use fetch::NavigationFetch;

#[derive(Clone, Copy, Debug)]
pub(super) enum HistoryMode {
    Push,
    Existing,
    Script,
    ScriptPush,
    Replace,
    Recovery,
}

impl BrowserState {
    pub(super) fn approved_navigation_target(&self, input: &str) -> Result<String, &'static str> {
        let parsed = url::Url::parse(input).map_err(|_| "Invalid navigation URL")?;
        if matches!(parsed.scheme(), "http" | "https") {
            return Ok(input.to_owned());
        }
        self.app
            .protocol_handlers
            .borrow()
            .navigate(input)
            .ok_or("No approved handler for this URL scheme")
    }

    pub(super) unsafe fn open_url_in_new_tab(&mut self, url: String, foreground: bool) {
        match self.approved_navigation_target(&url) {
            Ok(target) => self.add_tab(Some(target), foreground),
            Err(error) => self.set_status(error),
        }
    }

    pub(super) unsafe fn navigate_from_address(&mut self) {
        let input = window_text(self.controls.address);
        self.navigate_from_input(&input, HistoryMode::Push, true);
    }

    pub(super) unsafe fn navigate_from_input(
        &mut self,
        input: &str,
        history_mode: HistoryMode,
        user_activation: bool,
    ) {
        match normalize_user_input(input) {
            Ok(url) if user_activation => self.begin_user_navigation(url, history_mode),
            Ok(url) => self.begin_navigation(url, history_mode),
            Err(error) => self.set_status(&error.to_string()),
        }
    }

    pub(super) unsafe fn begin_navigation(&mut self, url: String, history_mode: HistoryMode) {
        self.begin_navigation_for_tab(self.tabs.active_id(), url, history_mode, None);
    }

    unsafe fn begin_user_navigation(&mut self, url: String, history_mode: HistoryMode) {
        self.begin_navigation_request_for_tab(
            self.tabs.active_id(),
            url,
            history_mode,
            None,
            None,
            true,
        );
    }

    pub(super) unsafe fn begin_document_navigation(
        &mut self,
        url: String,
        history_mode: HistoryMode,
    ) {
        let id = self.tabs.active_id();
        let tab = self.tabs.active();
        let referrer = tab.current_url().map(str::to_owned);
        let user_activation = matches!(
            (tab.transient_activation, tab.navigation.active_document()),
            (Some((gesture_document, at)), Some(active_document))
                if gesture_document == active_document && at.elapsed() <= Duration::from_secs(5)
        );
        self.begin_navigation_request_for_tab(
            id,
            url,
            history_mode,
            referrer,
            None,
            user_activation,
        );
    }

    pub(super) unsafe fn begin_navigation_for_tab(
        &mut self,
        id: TabId,
        url: String,
        history_mode: HistoryMode,
        referrer: Option<String>,
    ) {
        self.begin_navigation_request_for_tab(id, url, history_mode, referrer, None, false);
    }

    pub(super) unsafe fn begin_navigation_request_for_tab(
        &mut self,
        id: TabId,
        url: String,
        history_mode: HistoryMode,
        referrer: Option<String>,
        post_body: Option<FormPost>,
        user_activation: bool,
    ) {
        let url = match self.approved_navigation_target(&url) {
            Ok(target) => target,
            Err(error) => {
                self.set_status(error);
                return;
            }
        };
        let page_scale = self.page_scale().max(f32::EPSILON);
        let is_active = self.tabs.active_id() == id && !self.processing_background_tab;
        if is_active {
            self.exit_pointer_lock();
            self.exit_page_fullscreen();
            self.cancel_scroll_animation();
            self.retire_benchmark_wheel_trace();
        }
        self.retire_page_services_for_tab(id);
        let Some((generation, signal)) = self
            .tabs
            .get_mut(id)
            .and_then(|tab| tab.begin_page_load(&url, history_mode, page_scale))
        else {
            return;
        };
        // A full document navigation is a renderer ownership boundary. The previous page may be
        // inside uninterruptible script, layout, or IPC work, so do not let its process delay the
        // replacement document or carry stale queued work across the navigation.
        self.replace_renderer_for_navigation(id);
        self.start_renderer_for(id);
        self.ensure_renderer_monitoring();
        self.update_renderer_tab_title(id, &url);
        self.show_navigation_start(&url, is_active);

        let navigation_thread = NavigationFetch {
            tab: id,
            generation,
            url,
            signal,
            referrer,
            post_body,
            user_activation,
            client: Arc::clone(&self.http_client),
            services: self.app.worker_services.clone(),
            metrics: Arc::clone(&self.metrics),
            tab_router: self.app.tab_router.clone(),
        }
        .spawn();
        if let Err(error) = navigation_thread {
            if let Some(tab) = self.tabs.get_mut(id) {
                tab.navigation.fail();
                tab.status_text = format!("Could not start navigation: {error}");
                tab.incidents
                    .record("navigation", format!("thread start failed: {error}"));
            }
            if is_active {
                self.set_status(&format!("Could not start navigation: {error}"));
            }
        }
    }

    fn retire_benchmark_wheel_trace(&mut self) {
        if let Some(document) = self.navigation.active_document()
            && let Some(benchmark) = self.benchmark.as_mut()
        {
            benchmark.wheel_trace.retire_document(document);
        }
    }

    unsafe fn retire_page_services_for_tab(&mut self, id: TabId) {
        // Audio belongs to the document being replaced, not the next generation.
        self.retire_database_for_tab(id);
        self.retire_speech_for_tab(id);
        self.retire_notifications_for_tab(id);
        self.retire_permissions_for_tab(id);
        self.retire_credentials_for_tab(id);
        self.retire_hardware_for_tab(id);
        self.retire_geolocation_for_tab(id);
        self.retire_media_devices_for_tab(id);
        self.retire_capture_for_document(id);
        self.retire_sensors_for_tab(id);
        self.retire_wake_locks_for_tab(id);
    }

    unsafe fn show_navigation_start(&mut self, url: &str, is_active: bool) {
        if !is_active {
            InvalidateRect(self.window, null(), 0);
            return;
        }
        self.apply_current_pointer_cursor();
        self.update_active_tab_title(url);
        self.stop_script_runtime_wakeup();
        self.update_history_buttons();
        let mut schedule_filmstrip = false;
        if let Some(benchmark) = self.benchmark.as_mut()
            && benchmark.navigation_started.is_none()
        {
            benchmark.navigation_started = Some(Instant::now());
            schedule_filmstrip = true;
        }
        set_window_text(self.controls.address, url);
        self.set_status(&format!("Loading {url} …"));
        if schedule_filmstrip {
            self.schedule_benchmark_filmstrip();
        }
    }
}
