//! What a tab forgets and records when a full page load begins.

use super::super::tab_state::{BrowserTab, HistoryEntry};
use super::*;
use better_web_browser::fetch::FetchSignal;
use better_web_browser::renderer_protocol::{PointerCursor, ScrollRestorationMode};

impl BrowserTab {
    /// Returns the new load's generation and abort signal, or `None` when recovery is refused.
    pub(super) fn begin_page_load(
        &mut self,
        url: &str,
        history_mode: HistoryMode,
        page_scale: f32,
    ) -> Option<(u64, FetchSignal)> {
        self.incidents.navigations = self.incidents.navigations.saturating_add(1);
        self.incidents.begin_load(url);
        self.incidents
            .record("navigation", format!("begin {history_mode:?}: {url}"));
        self.document_fetch.abort();
        self.renderer_websockets.cancel_all();
        self.peer_sockets.close_all();
        self.document_fetch = FetchController::new();
        let generation = match history_mode {
            HistoryMode::Recovery => self.navigation.begin_recovery()?,
            _ => self.navigation.begin(),
        };
        self.reset_renderer_state();
        // The renderer is replaced for every full navigation. No older entry can retain
        // an identity that would authorize a same-document traversal into that process.
        self.retire_history_documents();
        if !matches!(history_mode, HistoryMode::Existing) {
            let outgoing_y = self.scroll_y.max(0) as f32 / page_scale;
            if let Some(entry) = self.history.get_mut(self.history_index) {
                entry.scroll_y = Some(outgoing_y);
            }
        }
        self.record_page_load(url, history_mode);
        self.pending_history_scroll_y =
            matches!(history_mode, HistoryMode::Existing | HistoryMode::Recovery)
                .then(|| self.history.get(self.history_index))
                .flatten()
                .filter(|entry| entry.scroll_restoration == ScrollRestorationMode::Auto)
                .and_then(|entry| entry.scroll_y);
        self.crashed = false;
        url.clone_into(&mut self.omnibox_text);
        url.clone_into(&mut self.title);
        self.status_text = format!("Loading {url} …");
        Some((generation, self.document_fetch.signal()))
    }

    fn reset_renderer_state(&mut self) {
        self.renderer_input_sequence = 0;
        self.wheel_gesture = Default::default();
        self.native_text_generation = 0;
        self.suppress_page_control_edit = false;
        self.pointer_cursor_request = None;
        self.pointer_cursor = PointerCursor::Default;
        self.renderer_input_poll_budget = 0;
        self.pending_renderer_inputs.clear();
        self.pending_text_selections.clear();
        self.history_traversals.clear();
        self.renderer_revision = 0;
        self.video_presentation = Default::default();
        self.last_renderer_snapshot = None;
        self.renderer_load_metrics = None;
        self.page_diagnostics = Default::default();
        self.renderer_next_timer = None;
        self.renderer_runtime_clock = None;
        self.renderer_clock_pending = false;
        self.renderer_work_pending = false;
        self.last_scroll_activity = None;
        self.performance = TabPerformance::default();
        self.scroll_animation = Default::default();
    }

    fn record_page_load(&mut self, url: &str, history_mode: HistoryMode) {
        if !matches!(history_mode, HistoryMode::ScriptPush | HistoryMode::Script) {
            self.script_navigation.reset(url);
        }
        match history_mode {
            HistoryMode::Push | HistoryMode::ScriptPush => {
                if self.current_url() != Some(url) {
                    self.push_history_entry(HistoryEntry::new(url.to_owned()));
                } else {
                    self.replace_current_history_url(url.to_owned());
                }
            }
            HistoryMode::Existing | HistoryMode::Recovery => {}
            HistoryMode::Script | HistoryMode::Replace => {
                self.replace_current_history_url(url.to_owned());
            }
        }
    }
}
