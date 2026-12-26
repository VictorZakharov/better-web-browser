//! Commits browser-fetched bytes to the page-owning renderer and installs validated output.

mod metrics;
mod painting;
mod presentation;
mod resources;
mod submission;
mod video;

use super::paint_primitives::screen_rect;
use super::*;
use better_web_browser::renderer_protocol::{
    DocumentStart, DocumentState, PresentedViewport, RendererPresentation,
};

#[derive(Clone)]
pub(super) struct LoadedPage {
    pub(super) stream: Option<better_web_browser::renderer_process::NavigationBody>,
    pub(super) body: Vec<u8>,
    pub(super) final_url: String,
    pub(super) redirected: bool,
    pub(super) status: u16,
    pub(super) content_type: String,
    pub(super) policy: std::sync::Arc<better_web_browser::fetch::csp::PolicyContainer>,
    pub(super) screen_wake_lock_allowed: bool,
    pub(super) bytes: u64,
    pub(super) network_time: Duration,
}

impl LoadedPage {
    pub(super) fn home() -> Self {
        Self {
            stream: None,
            body: HOME_HTML.as_bytes().to_vec(),
            final_url: HOME_URL.into(),
            redirected: false,
            status: 200,
            content_type: "text/html".into(),
            policy: Default::default(),
            screen_wake_lock_allowed: true,
            bytes: HOME_HTML.len() as u64,
            network_time: Duration::ZERO,
        }
    }
}

#[derive(Default)]
pub(super) struct RendererLoadMetrics {
    pub(super) final_url: String,
    pub(super) status: u16,
    pub(super) bytes: u64,
    pub(super) network_time: Duration,
}

pub(super) struct LoadMessage {
    pub generation: u64,
    pub result: Result<NavigationResult, String>,
}

pub(super) enum NavigationResult {
    Headers(LoadedPage),
    Complete { bytes: u64, network_time: Duration },
}

impl BrowserState {
    pub(super) unsafe fn finish_navigation(&mut self, message: LoadMessage) {
        match message.result {
            Ok(NavigationResult::Headers(page)) => {
                let completed = Self::network_incident(&page);
                if !self.navigation.accept_page(message.generation, page) {
                    return;
                }
                self.incidents.record("navigation", completed);
                self.incidents.load_headers();
                self.submit_pending_renderer_document();
            }
            Ok(NavigationResult::Complete {
                bytes,
                network_time,
            }) if message.generation == self.navigation.generation() => {
                self.finish_network_transfer(bytes, network_time);
            }
            Err(error) if message.generation == self.navigation.generation() => {
                self.fail_navigation(error);
            }
            Ok(NavigationResult::Complete { .. }) | Err(_) => {}
        }
    }

    fn finish_network_transfer(&mut self, bytes: u64, network_time: Duration) {
        self.navigation.network_complete(bytes, network_time);
        if let Some(metrics) = self.renderer_load_metrics.as_mut() {
            metrics.bytes = bytes;
            metrics.network_time = network_time;
        }
        if let Some(benchmark) = self.benchmark.as_mut() {
            benchmark.network_time = network_time;
            benchmark.bytes = bytes;
        }
        self.incidents.load_network_complete();
        self.incidents.record(
            "navigation",
            format!(
                "network complete: {bytes} bytes, {:.1} ms",
                network_time.as_secs_f64() * 1000.0
            ),
        );
    }

    unsafe fn fail_navigation(&mut self, error: String) {
        if self.navigation.active_document().is_some() {
            // The broker carries the same failure to the renderer. Retire the UI's
            // active transaction as well instead of leaving a partial page interactive.
            self.document_fetch.abort();
            self.contain_page_engine_failure(
                self.id,
                format!("navigation response failed: {error}"),
            );
            return;
        }
        self.navigation.fail();
        self.incidents
            .record("navigation", format!("load failed: {error}"));
        self.set_status(&format!("Load failed: {error}"));
        if let Some(benchmark) = self.benchmark.as_mut() {
            benchmark.error = Some(error);
            benchmark.page_ready = benchmark.process_started.elapsed();
        }
        self.schedule_benchmark_finish();
    }

    pub(super) unsafe fn submit_pending_renderer_document_for(&mut self, id: tabs::TabId) {
        self.process_for_tab(id, |state| state.submit_pending_renderer_document());
    }

    pub(super) unsafe fn renderer_viewport(&self) -> PresentedViewport {
        let mut client: Rect = std::mem::zeroed();
        GetClientRect(self.window, &mut client);
        let scale = self.page_scale();
        let width = client.right.max(1) as f32 / scale;
        const SM_CXVSCROLL: i32 = 2;
        let scrollbar_absent = !self.fullscreen.is_active()
            && GetWindowLongPtrW(self.window, GWL_STYLE) as u32 & WS_VSCROLL == 0;
        let overflow_width = if scrollbar_absent {
            let scrollbar = GetSystemMetricsForDpi(SM_CXVSCROLL, self.dpi);
            (client.right - scrollbar).max(1) as f32 / scale
        } else {
            width
        };
        PresentedViewport {
            width,
            overflow_width: overflow_width.min(width),
            height: self.viewport_height().max(1) as f32 / scale,
            style_width: if self.media_viewport_width > 0.0 {
                self.media_viewport_width
            } else {
                width
            },
            dpi: self.dpi,
            prefers_dark_color_scheme: self.app.prefers_dark_color_scheme.get(),
            refresh_rate: self.display_timing.rate,
        }
    }
}
