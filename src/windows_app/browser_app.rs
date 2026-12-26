//! Process-wide browser services and UI-thread window ownership.

use super::renderer_lifecycle::{RendererTaskRegistry, SharedRendererRegistry};
use super::tab_state::ClosedTab;
use super::tabs::{RecentlyClosedTabs, TabId};
use super::*;
use better_web_browser::branding::UserAgentMode;
use std::cell::{Cell, RefCell};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub(super) struct TabMessageRouter {
    // Background work addresses a stable tab identity instead of a window.
    // Rebinding here lets in-flight completions follow a detached/redocked tab.
    destinations: Arc<Mutex<HashMap<TabId, usize>>>,
}

impl TabMessageRouter {
    pub(super) fn bind(&self, id: TabId, window: Hwnd) {
        self.destinations
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(id, window as usize);
    }

    pub(super) fn unbind(&self, id: TabId) {
        self.destinations
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&id);
    }

    pub(super) fn destination(&self, id: TabId) -> Option<usize> {
        self.destinations
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&id)
            .copied()
    }
}

pub(super) struct BrowserApplication {
    pub(super) instance: Hinstance,
    pub(super) profile: PathBuf,
    pub(super) active_user_agent_mode: UserAgentMode,
    pub(super) selected_user_agent_mode: Cell<UserAgentMode>,
    pub(super) active_memory_budget: better_web_browser::renderer_budget::RendererBudget,
    pub(super) selected_memory_budget: Cell<better_web_browser::renderer_budget::RendererBudget>,
    pub(super) metrics: Arc<BrowserMetrics>,
    pub(super) http_client: Arc<winhttp::HttpClient>,
    pub(super) storage_coordinator: better_web_browser::storage::StorageCoordinator,
    pub(super) broadcast_channels:
        RefCell<better_web_browser::broadcast_channel::BroadcastRegistry>,
    pub(super) database_worker: Arc<super::renderer_fetch::DatabaseWorker>,
    pub(super) worker_services: super::worker_services::WorkerServices,
    pub(super) speech_service: super::speech_synthesis::SpeechSynthesisService,
    pub(super) sensor_service: super::sensors::SensorService,
    pub(super) notifications: RefCell<super::notifications::NotificationService>,
    pub(super) protocol_handlers: RefCell<better_web_browser::protocol_handlers::Registry>,
    pub(super) clipboard: RefCell<super::clipboard::ClipboardService>,
    pub(super) credentials: RefCell<super::credentials::CredentialService>,
    pub(super) hardware: super::hardware::HardwareService,
    pub(super) permissions: RefCell<super::permissions::PermissionService>,
    pub(super) geolocation: RefCell<super::geolocation::GeolocationService>,
    pub(super) media_devices: RefCell<super::media_devices::MediaDeviceService>,
    pub(super) capture: RefCell<super::capture::CaptureCoordinator>,
    pub(super) capture_service: RefCell<super::capture::CaptureService>,
    pub(super) display_captures: RefCell<super::display_capture::DisplayCaptures>,
    pub(super) wake_locks:
        RefCell<super::wake_lock::WakeLockService<super::wake_lock::native::DisplayPowerRequest>>,
    pub(super) renderer_registry: SharedRendererRegistry,
    pub(super) tab_router: TabMessageRouter,
    pub(super) prefers_dark_color_scheme: Cell<bool>,
    windows: RefCell<Vec<Hwnd>>,
    recently_closed_tabs: RefCell<RecentlyClosedTabs<ClosedTab>>,
    // Rust drops fields in declaration order: release the profile only after
    // every browser-owned service and store has finished dropping.
    _profile_lock: File,
}

fn load_preferences(
    profile: &Path,
) -> Result<
    (
        UserAgentMode,
        better_web_browser::renderer_budget::RendererBudget,
    ),
    String,
> {
    Ok((
        super::user_agent_preferences::load(profile)?,
        super::memory_preferences::load(profile)?,
    ))
}

fn open_database_worker(
    profile: &Path,
    local_storage: &Arc<better_web_browser::storage::LocalStorage>,
) -> Result<Arc<super::renderer_fetch::DatabaseWorker>, String> {
    let indexed_db = Arc::new(
        better_web_browser::indexed_db::IndexedDb::open(profile.join("indexed-db.json"))
            .map_err(|error| error.to_string())?,
    );
    let cache_storage = Arc::new(
        better_web_browser::cache_storage::CacheStorage::open(profile.join("cache-storage.json"))
            .map_err(|error| error.to_string())?,
    );
    let worker = super::renderer_fetch::DatabaseWorker::new(
        indexed_db,
        cache_storage,
        Arc::clone(local_storage),
    )?;
    Ok(Arc::new(worker))
}

type LocalData = (
    Arc<better_web_browser::storage::LocalStorage>,
    Arc<super::renderer_fetch::DatabaseWorker>,
);

fn open_local_data(profile: &Path) -> Result<LocalData, String> {
    let local_storage = Arc::new(
        better_web_browser::storage::LocalStorage::open(profile.join("local-storage.json"))
            .map_err(|error| error.to_string())?,
    );
    let database_worker = open_database_worker(profile, &local_storage)?;
    Ok((local_storage, database_worker))
}

impl BrowserApplication {
    pub(super) fn new(
        instance: Hinstance,
        metrics: Arc<BrowserMetrics>,
    ) -> Result<Rc<Self>, String> {
        let profile = super::profile::directory()?;
        let profile_lock = super::profile::acquire_exclusive_lock(&profile)?;
        let (user_agent_mode, memory_budget) = load_preferences(&profile)?;
        let (local_storage, database_worker) = open_local_data(&profile)?;

        let speech_service = super::speech_synthesis::SpeechSynthesisService::spawn()?;
        let sensor_service = super::sensors::SensorService::spawn()?;
        let protocol_handlers = better_web_browser::protocol_handlers::Registry::open(&profile)?;
        let tab_router = TabMessageRouter::default();
        let capture_service = super::capture::CaptureService::new(
            std::env::current_exe().map_err(|error| error.to_string())?,
            tab_router.clone(),
        );
        let http_client = Arc::new(winhttp::HttpClient::with_profile_user_agent(
            &profile,
            user_agent_mode,
        )?);
        let worker_services = super::worker_services::WorkerServices::open(
            &profile,
            Arc::clone(&http_client),
            Arc::clone(&database_worker),
            tab_router.clone(),
            user_agent_mode,
            memory_budget,
        );
        Ok(Rc::new(Self {
            worker_services,
            instance,
            profile: profile.clone(),
            active_user_agent_mode: user_agent_mode,
            selected_user_agent_mode: Cell::new(user_agent_mode),
            active_memory_budget: memory_budget,
            selected_memory_budget: Cell::new(memory_budget),
            metrics,
            http_client,
            storage_coordinator: better_web_browser::storage::StorageCoordinator::new(
                local_storage,
            ),
            broadcast_channels: RefCell::new(Default::default()),
            database_worker,
            speech_service,
            sensor_service,
            notifications: RefCell::new(super::notifications::NotificationService::default()),
            protocol_handlers: RefCell::new(protocol_handlers),
            clipboard: RefCell::new(super::clipboard::ClipboardService::default()),
            permissions: RefCell::new(super::permissions::PermissionService::default()),
            credentials: RefCell::new(super::credentials::CredentialService::default()),
            hardware: super::hardware::HardwareService::default(),
            geolocation: RefCell::new(super::geolocation::GeolocationService::default()),
            media_devices: RefCell::new(super::media_devices::MediaDeviceService::default()),
            capture: RefCell::new(super::capture::CaptureCoordinator::default()),
            capture_service: RefCell::new(capture_service),
            display_captures: RefCell::default(),
            wake_locks: RefCell::new(super::wake_lock::WakeLockService::new(Default::default())),
            renderer_registry: Arc::new(Mutex::new(RendererTaskRegistry::default())),
            tab_router,
            prefers_dark_color_scheme: Cell::new(super::color_scheme::prefers_dark_color_scheme()),
            windows: RefCell::new(Vec::new()),
            recently_closed_tabs: RefCell::new(RecentlyClosedTabs::new()),
            _profile_lock: profile_lock,
        }))
    }

    pub(super) fn register_window(&self, window: Hwnd) {
        let mut windows = self.windows.borrow_mut();
        if !windows.contains(&window) {
            windows.push(window);
        }
    }

    pub(super) fn unregister_window(&self, window: Hwnd) {
        self.windows
            .borrow_mut()
            .retain(|candidate| *candidate != window);
    }

    pub(super) fn window_count(&self) -> usize {
        self.windows.borrow().len()
    }

    pub(super) fn window_handles(&self) -> Vec<Hwnd> {
        self.windows.borrow().clone()
    }

    pub(super) fn remember_closed_tab(&self, tab: ClosedTab) {
        self.recently_closed_tabs.borrow_mut().push(tab);
    }

    pub(super) fn pop_closed_tab(&self) -> Option<ClosedTab> {
        self.recently_closed_tabs.borrow_mut().pop()
    }

    pub(super) fn recent_closed_tabs(&self) -> Vec<ClosedTab> {
        self.recently_closed_tabs
            .borrow()
            .iter_newest()
            .cloned()
            .collect()
    }

    pub(super) fn take_closed_tab(&self, id: u64) -> Option<ClosedTab> {
        self.recently_closed_tabs
            .borrow_mut()
            .remove_where(|tab| tab.id == id)
    }

    pub(super) unsafe fn state_pointer(&self, window: Hwnd) -> Option<*mut BrowserState> {
        if !self.windows.borrow().contains(&window) {
            return None;
        }
        let pointer = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut BrowserState;
        (!pointer.is_null()).then_some(pointer)
    }

    pub(super) unsafe fn browser_for_message(
        &self,
        message_window: Hwnd,
    ) -> Option<(Hwnd, *mut BrowserState)> {
        let parent = GetParent(message_window);
        for window in self.window_handles() {
            let Some(state) = self.state_pointer(window) else {
                continue;
            };
            let popup = (*state).tab_search_window;
            if message_window == window
                || parent == window
                || (!popup.is_null() && (message_window == popup || parent == popup))
            {
                return Some((window, state));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_message_routes_follow_a_tab_between_windows_and_clear_on_close() {
        let router = TabMessageRouter::default();
        let id = TabId::allocate();
        router.bind(id, 0x101_usize as Hwnd);
        assert_eq!(router.destination(id), Some(0x101));

        router.bind(id, 0x202_usize as Hwnd);
        assert_eq!(router.destination(id), Some(0x202));

        router.unbind(id);
        assert_eq!(router.destination(id), None);
    }
}
