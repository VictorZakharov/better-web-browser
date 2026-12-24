//! Browser-window ownership and application lifecycle state.

use super::browser_app::BrowserApplication;
use super::browser_navigation::HistoryMode;
use super::fullscreen::FullscreenState;
use super::pointer_lock::PointerLockState;
use super::renderer_lifecycle::{RendererMonitor, SharedRendererRegistry};
use super::tab_drag::TabDragGesture;
use super::tab_state::BrowserTab;
use super::tabs::{TabCollection, TabId};
use super::*;
use std::ops::{Deref, DerefMut};
use std::rc::Rc;

pub(super) struct BrowserState {
    pub(super) app: Rc<BrowserApplication>,
    pub(super) instance: Hinstance,
    pub(super) window: Hwnd,
    pub(super) controls: Controls,
    pub(super) accessibility: AccessibilityState,
    pub(super) fonts: Option<Fonts>,
    pub(super) content_brush: Hbrush,
    pub(super) omnibox_brush: Hbrush,
    pub(super) dpi: u32,
    pub(super) dpi_override: Option<u32>,
    pub(super) chrome: ChromeLayout,
    pub(super) processing_background_tab: bool,
    pub(super) suppress_page_control_focus: bool,
    pub(super) background_tab_origin: Option<TabId>,
    pub(super) tab_drag: Option<TabDragGesture>,
    pub(super) tab_drop_index: Option<usize>,
    pub(super) hovered_tab: Option<TabId>,
    pub(super) tabs: TabCollection<BrowserTab>,
    pub(super) startup_url: Option<String>,
    pub(super) open_task_manager_on_start: bool,
    pub(super) benchmark: Option<BenchmarkRun>,
    pub(super) metrics: Arc<BrowserMetrics>,
    pub(super) http_client: Arc<winhttp::HttpClient>,
    pub(super) task_window: Hwnd,
    pub(super) tab_search_window: Hwnd,
    pub(super) tab_search_edit: Hwnd,
    pub(super) performance_window: Hwnd,
    pub(super) performance_panel_visible: bool,
    pub(super) performance_detail_scroll: usize,
    pub(super) renderer_registry: SharedRendererRegistry,
    pub(super) renderer_monitor: RendererMonitor,
    pub(super) runtime_wakeup: runtime::RuntimeWakeup,
    pub(super) display_timing: super::display_timing::DisplayTiming,
    pub(super) paint_opportunity: paint_service::PaintOpportunity,
    pub(super) gpu_compositor: Option<gpu_composition::Compositor>,
    pub(super) gpu_devices: gpu_composition::devices::Devices,
    pub(super) gpu_composition_pending: bool,
    pub(super) gpu_composition_wait_since: Option<Instant>,
    pub(super) motion_schedule: super::gpu_composition::motion::MotionSchedule,
    pub(super) media_viewport_width: f32,
    pub(super) outer_window_width: i32,
    pub(super) fullscreen: FullscreenState,
    pub(super) pointer_lock: PointerLockState,
    pub(super) file_picker_backend: Box<dyn super::file_picker::FilePickerBackend>,
    pub(super) file_picker_open: Option<super::file_picker::PickerIdentity>,
}

impl BrowserState {
    pub(super) fn new(app: Rc<BrowserApplication>, options: LaunchOptions) -> Result<Self, String> {
        let tabs = TabCollection::new(BrowserTab::new(TabId::first()));
        Ok(Self::with_tabs(app, tabs, options))
    }

    pub(super) fn detached_placeholder(app: Rc<BrowserApplication>) -> Self {
        let tabs = TabCollection::new(BrowserTab::new(TabId::allocate()));
        Self::with_tabs(
            app,
            tabs,
            LaunchOptions {
                dpi_override: None,
                startup_url: None,
                open_task_manager: false,
                benchmark: None,
            },
        )
    }

    fn with_tabs(
        app: Rc<BrowserApplication>,
        tabs: TabCollection<BrowserTab>,
        options: LaunchOptions,
    ) -> Self {
        Self {
            instance: app.instance,
            window: null_mut(),
            controls: Controls::default(),
            accessibility: AccessibilityState::default(),
            fonts: None,
            content_brush: unsafe { CreateSolidBrush(rgb(250, 250, 248)) },
            omnibox_brush: unsafe { CreateSolidBrush(CHROME_THEME.field) },
            dpi: DEFAULT_DPI,
            dpi_override: options.dpi_override,
            chrome: ChromeLayout::default(),
            processing_background_tab: false,
            suppress_page_control_focus: false,
            background_tab_origin: None,
            tab_drag: None,
            tab_drop_index: None,
            hovered_tab: None,
            tabs,
            startup_url: options.startup_url,
            open_task_manager_on_start: options.open_task_manager,
            benchmark: options.benchmark,
            metrics: Arc::clone(&app.metrics),
            http_client: Arc::clone(&app.http_client),
            task_window: null_mut(),
            tab_search_window: null_mut(),
            tab_search_edit: null_mut(),
            performance_window: null_mut(),
            performance_panel_visible: false,
            performance_detail_scroll: 0,
            renderer_registry: Arc::clone(&app.renderer_registry),
            renderer_monitor: RendererMonitor::default(),
            runtime_wakeup: runtime::RuntimeWakeup::default(),
            display_timing: super::display_timing::DisplayTiming::default(),
            paint_opportunity: paint_service::PaintOpportunity::default(),
            gpu_compositor: None,
            gpu_devices: Default::default(),
            gpu_composition_pending: false,
            gpu_composition_wait_since: None,
            motion_schedule: Default::default(),
            media_viewport_width: 0.0,
            outer_window_width: 0,
            fullscreen: FullscreenState::default(),
            pointer_lock: PointerLockState::default(),
            file_picker_backend: Box::new(super::file_picker::NativeFilePicker),
            file_picker_open: None,
            app,
        }
    }

    pub(super) unsafe fn complete_startup(&mut self) {
        self.reset_media_viewport_width();
        if let Some(benchmark) = self.benchmark.as_mut() {
            benchmark.window_ready = benchmark.process_started.elapsed();
        }
        self.start_renderer();
        if self.open_task_manager_on_start {
            self.open_task_manager();
        }
        if let Some(url) = self.startup_url.take() {
            // The command-line URL is this tab's initial entry; the queued home page is
            // only the startup placeholder, not a Back destination.
            self.navigate_from_input(&url, HistoryMode::Replace, false);
        } else {
            SetFocus(self.controls.address);
        }
    }

    pub(super) unsafe fn complete_detached_startup(&mut self) {
        self.reset_media_viewport_width();
        let ids = self.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>();
        for id in ids {
            self.start_renderer_for(id);
        }
        self.ensure_renderer_monitoring();
        self.restore_active_tab_ui();
    }

    pub(super) fn scale(&self, dip: i32) -> i32 {
        scale_dip(dip, self.dpi)
    }

    pub(super) fn page_scale(&self) -> f32 {
        dpi_scale(self.dpi)
    }

    pub(super) unsafe fn reset_media_viewport_width(&mut self) {
        let mut client: Rect = std::mem::zeroed();
        if GetClientRect(self.window, &mut client) != 0 {
            // CSSOM innerWidth/media queries include a classic scrollbar. When a presented
            // page has a gutter, seeding from client width alone loses that space when the
            // scrollbar later disappears. Empty windows now start without a gutter.
            // https://drafts.csswg.org/cssom-view/#dom-window-innerwidth
            const SM_CXVSCROLL: i32 = 2;
            let scrollbar = if GetWindowLongPtrW(self.window, GWL_STYLE) as u32 & WS_VSCROLL != 0 {
                GetSystemMetricsForDpi(SM_CXVSCROLL, self.dpi)
            } else {
                0
            };
            self.media_viewport_width =
                media_width_from_client(client.right, scrollbar, self.page_scale());
        }
        let mut outer: Rect = std::mem::zeroed();
        if GetWindowRect(self.window, &mut outer) != 0 {
            self.outer_window_width = outer.width();
        }
    }

    pub(super) unsafe fn track_media_viewport_resize(&mut self) {
        let mut outer: Rect = std::mem::zeroed();
        if GetWindowRect(self.window, &mut outer) == 0 {
            return;
        }
        let width = outer.width();
        if self.outer_window_width == 0 || self.media_viewport_width <= 0.0 {
            self.reset_media_viewport_width();
            return;
        }
        let physical_delta = width - self.outer_window_width;
        // A classic scrollbar can change the Win32 client width without changing the CSS
        // media viewport. Only an outer-window resize changes the media-query width.
        if physical_delta != 0 {
            self.media_viewport_width = resized_media_viewport_width(
                self.media_viewport_width,
                physical_delta,
                self.page_scale(),
            );
        }
        self.outer_window_width = width;
    }

    pub(super) fn toolbar_height(&self) -> i32 {
        if self.fullscreen.is_active() {
            0
        } else {
            self.scale(TOOLBAR_HEIGHT_DIP)
        }
    }

    pub(super) fn status_height(&self) -> i32 {
        if self.fullscreen.is_active() {
            0
        } else {
            self.scale(STATUS_HEIGHT_DIP)
        }
    }

    pub(super) unsafe fn set_status(&mut self, status: &str) {
        self.status_text.clear();
        self.status_text.push_str(status);
        if !self.processing_background_tab && !self.window.is_null() {
            InvalidateRect(self.window, &self.chrome.status, 0);
            let toolbar = Rect {
                left: 0,
                top: 0,
                right: self.chrome.status.right,
                bottom: self.toolbar_height(),
            };
            InvalidateRect(self.window, &toolbar, 0);
        }
    }

    pub(super) unsafe fn open_task_manager(&mut self) {
        match task_manager::open(
            self.task_window,
            self.window,
            self.instance,
            self.dpi,
            Arc::clone(&self.metrics),
            Arc::clone(&self.renderer_registry),
        ) {
            Ok(window) => self.task_window = window,
            Err(error) => self.set_status(&error),
        }
    }
}

impl Deref for BrowserState {
    type Target = BrowserTab;

    fn deref(&self) -> &Self::Target {
        self.tabs.active()
    }
}

impl DerefMut for BrowserState {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.tabs.active_mut()
    }
}

impl Drop for BrowserState {
    fn drop(&mut self) {
        unsafe {
            self.release_pointer_lock(false);
            self.stop_renderer_monitor();
            self.stop_script_runtime_wakeup();
            KillTimer(self.window, ID_PERFORMANCE_MONITOR_TIMER);
            KillTimer(self.window, ID_SCROLL_ANIMATION_TIMER);
            let ids = self.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>();
            for id in ids {
                self.app
                    .broadcast_channels
                    .borrow_mut()
                    .retire_tab(id.get());
                self.app.tab_router.unbind(id);
                self.remove_renderer_tab(id);
            }
            if !self.content_brush.is_null() {
                DeleteObject(self.content_brush);
            }
            if !self.omnibox_brush.is_null() {
                DeleteObject(self.omnibox_brush);
            }
        }
    }
}
