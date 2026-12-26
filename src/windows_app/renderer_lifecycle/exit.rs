//! Terminal renderer recovery follows the completed FIFO output turn.

use super::*;
use crate::windows_app::navigation_transaction::PresentationDeadline;
use better_web_browser::renderer_budget::RendererBudget;
use better_web_browser::renderer_process::{
    RendererCrashSurface, RendererExit, RendererExitReason,
};

impl BrowserState {
    pub(super) unsafe fn finish_renderer_exit(
        &mut self,
        id: TabId,
        title: &str,
        exit: RendererExit,
    ) {
        self.revoke_exited_renderer(id);
        let crash_surface = exit.crash_surface();
        let task_budget_exceeded = matches!(exit.reason, RendererExitReason::TaskBudgetExceeded(_));
        self.update_renderer_status(id, title, |status| {
            status.phase = RendererLifecyclePhase::Exited;
            status.last_exit = Some(exit);
        });
        if task_budget_exceeded && self.reload_after_task_budget(id) {
            return;
        }
        match self.begin_exit_recovery(id) {
            Some(PresentationDeadline::Retry) => {
                if self.tabs.active_id() == id {
                    self.apply_current_pointer_cursor();
                    self.set_status("Renderer exited before first paint; retrying once …");
                }
                self.start_renderer_for(id);
                self.ensure_renderer_monitoring();
                return;
            }
            Some(PresentationDeadline::Failed) => {
                let detail = crash_surface
                    .as_ref()
                    .map(|surface| {
                        format!(
                            "renderer exited before first paint after a clean retry: {}",
                            surface.detail
                        )
                    })
                    .unwrap_or_else(|| {
                        "renderer exited before first paint after a clean retry".into()
                    });
                self.contain_page_engine_failure(id, detail);
                return;
            }
            None => {}
        }
        let status = crash_surface.map(|surface| self.crash_status(&surface));
        self.settle_exited_tab(id, status);
    }

    unsafe fn revoke_exited_renderer(&mut self, id: TabId) {
        self.app
            .broadcast_channels
            .borrow_mut()
            .retire_tab(id.get());
        // Revoke hardware before any recovery path replaces the renderer.
        self.retire_capture_for_document(id);
        self.retire_sensors_for_tab(id);
        self.retire_wake_locks_for_tab(id);
        self.retire_permissions_for_tab(id);
        self.retire_credentials_for_tab(id);
        self.retire_hardware_for_tab(id);
        self.app.worker_services.retire_tab(id);
        if let Some(tab) = self.tabs.get_mut(id) {
            tab.pending_renderer_inputs.clear();
        }
    }

    /// Reports whether a recovery navigation took over the tab.
    unsafe fn reload_after_task_budget(&mut self, id: TabId) -> bool {
        let recovery_url = self
            .tabs
            .get_mut(id)
            .filter(|tab| !tab.navigation.is_loading())
            .and_then(|tab| tab.current_url().map(str::to_owned));
        let Some(url) = recovery_url else {
            return false;
        };
        if self.tabs.active_id() == id {
            self.set_status("Renderer stopped responding; reloading once …");
        }
        self.begin_navigation_for_tab(id, url, browser_navigation::HistoryMode::Recovery, None);
        self.tabs
            .get_mut(id)
            .is_some_and(|tab| tab.navigation.is_loading())
    }

    fn begin_exit_recovery(&mut self, id: TabId) -> Option<PresentationDeadline> {
        let tab = self.tabs.get_mut(id)?;
        let recovery = tab.navigation.renderer_exited();
        if recovery.is_some() {
            tab.storage_subscription = None;
            tab.deferred_renderer_events.clear();
            tab.renderer_session.take();
            tab.renderer_clock_pending = false;
            tab.renderer_work_pending = false;
            tab.pointer_cursor_request = None;
            tab.pointer_cursor = better_web_browser::renderer_protocol::PointerCursor::Default;
        }
        recovery
    }

    fn crash_status(&self, surface: &RendererCrashSurface) -> String {
        // Large games end at the default memory limit, which no error of theirs can name.
        let hint = match self.app.active_memory_budget {
            RendererBudget::Standard => format!(
                " If this page is a large 3D game, first choose Options > {} and restart Breeze.",
                RendererBudget::Graphics.label()
            ),
            RendererBudget::Graphics => String::new(),
        };
        format!(
            "{}: {}. Reload to restart the renderer.{hint}",
            surface.title, surface.detail
        )
    }

    unsafe fn settle_exited_tab(&mut self, id: TabId, status: Option<String>) {
        self.retire_database_for_tab(id);
        if let Some(tab) = self.tabs.get_mut(id) {
            if let Some(status) = status.as_ref() {
                tab.mark_crashed(status.clone());
            } else {
                tab.renderer_session.take();
            }
            tab.pointer_cursor_request = None;
            tab.pointer_cursor = better_web_browser::renderer_protocol::PointerCursor::Default;
        }
        if self.tabs.active_id() != id {
            return;
        }
        self.apply_current_pointer_cursor();
        if let Some(status) = status {
            self.set_status(&status);
            self.refresh_accessibility_full();
        }
    }
}
