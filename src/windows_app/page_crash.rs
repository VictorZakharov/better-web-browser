//! Browser-owned containment and presentation state for recoverable page-engine failures.

use super::tabs::TabId;
use super::*;
use std::any::Any;

pub(super) fn panic_detail(payload: Box<dyn Any + Send>) -> String {
    let detail = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&'static str>().copied())
        .unwrap_or("unknown page-engine panic");
    detail.chars().take(400).collect()
}

impl BrowserState {
    pub(super) unsafe fn contain_page_engine_failure(&mut self, id: TabId, detail: String) {
        self.app
            .broadcast_channels
            .borrow_mut()
            .retire_tab(id.get());
        let status =
            format!("Page engine stopped after an internal error: {detail}. Reload to try again.");
        self.retire_database_for_tab(id);
        self.retire_permissions_for_tab(id);
        self.retire_credentials_for_tab(id);
        self.retire_hardware_for_tab(id);
        self.app.worker_services.retire_tab(id);
        self.retire_capture_for_document(id);
        self.retire_sensors_for_tab(id);
        self.retire_wake_locks_for_tab(id);
        if let Some(tab) = self.tabs.get_mut(id) {
            tab.incidents.record("fatal", &detail);
            tab.mark_crashed(status.clone());
        }

        if let Some(original) = self.background_tab_origin.take()
            && self.tabs.contains(original)
        {
            self.tabs.activate(original);
        }
        self.processing_background_tab = false;
        if self.tabs.active_id() == id {
            self.stop_script_runtime_wakeup();
            self.apply_current_pointer_cursor();
            self.set_status(&status);
        }
        self.update_scrollbar();
        self.refresh_accessibility_full();
        InvalidateRect(self.window, null(), 0);
        if let Some(benchmark) = self.benchmark.as_mut() {
            benchmark.error.get_or_insert(detail);
            benchmark.page_ready = benchmark.process_started.elapsed();
            self.schedule_benchmark_finish();
        }
    }
}
