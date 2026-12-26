//! Nonblocking ownership of one sandboxed renderer lifecycle per browser tab.

mod event_batch;
mod event_routing;
mod events;
mod exit;
mod monitor;
pub(super) mod notifications;
mod turn_budget;

pub(super) use monitor::{RendererMonitor, flush_due_for_message};

use super::tabs::TabId;
use super::*;
use better_web_browser::renderer_process::{
    RendererExit, RendererLaunchOptions, RendererSession, RendererSnapshot,
};
use better_web_browser::renderer_protocol::BrowsingContextId;
use std::sync::{Arc, Mutex, mpsc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RendererLifecyclePhase {
    Starting,
    Running,
    Unresponsive,
    Exited,
    LaunchFailed,
}

#[derive(Clone, Debug)]
pub(super) struct RendererTaskStatus {
    pub(super) context_id: u64,
    pub(super) tab_title: String,
    pub(super) phase: RendererLifecyclePhase,
    pub(super) snapshot: Option<RendererSnapshot>,
    pub(super) restart_count: u32,
    pub(super) last_exit: Option<RendererExit>,
    pub(super) launch_error: Option<String>,
    pub(super) last_diagnostic: Option<String>,
}

impl RendererTaskStatus {
    pub(super) fn starting(context_id: u64, tab_title: String) -> Self {
        Self {
            context_id,
            tab_title,
            phase: RendererLifecyclePhase::Starting,
            snapshot: None,
            restart_count: 0,
            last_exit: None,
            launch_error: None,
            last_diagnostic: None,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct RendererTaskRegistry {
    pub(super) renderers: Vec<RendererTaskStatus>,
}

impl Default for RendererTaskRegistry {
    fn default() -> Self {
        Self {
            renderers: vec![RendererTaskStatus::starting(1, "New Tab".into())],
        }
    }
}

impl RendererTaskRegistry {
    fn renderer_mut(&mut self, context_id: u64, title: &str) -> &mut RendererTaskStatus {
        if let Some(index) = self
            .renderers
            .iter()
            .position(|renderer| renderer.context_id == context_id)
        {
            let renderer = &mut self.renderers[index];
            renderer.tab_title.clear();
            renderer.tab_title.push_str(title);
            renderer
        } else {
            self.renderers
                .push(RendererTaskStatus::starting(context_id, title.into()));
            self.renderers.last_mut().expect("renderer was appended")
        }
    }

    fn remove(&mut self, context_id: u64) {
        self.renderers
            .retain(|renderer| renderer.context_id != context_id);
    }
}

pub(super) type SharedRendererRegistry = Arc<Mutex<RendererTaskRegistry>>;

impl BrowserState {
    pub(super) unsafe fn start_renderer(&mut self) {
        self.start_renderer_for(self.tabs.active_id());
    }

    pub(super) unsafe fn replace_renderer_for_navigation(&mut self, id: TabId) {
        self.app
            .broadcast_channels
            .borrow_mut()
            .retire_tab(id.get());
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
        let session = self.tabs.get_mut(id).and_then(|tab| {
            tab.storage_subscription = None;
            tab.deferred_renderer_events.clear();
            tab.renderer_launch_receiver.take();
            tab.renderer_clock_pending = false;
            tab.renderer_work_pending = false;
            tab.renderer_session.take()
        });
        if let Some(session) = session {
            session.terminate_in_background();
        }
    }

    pub(super) unsafe fn start_renderer_for(&mut self, id: TabId) {
        let title = {
            let Some(tab) = self.tabs.get_mut(id) else {
                return;
            };
            if tab.renderer_launch_receiver.is_some() || tab.renderer_session.is_some() {
                return;
            }
            tab.incidents.record("renderer", "launch requested");
            tab.title.clone()
        };
        self.update_renderer_status(id, &title, |status| {
            status.phase = RendererLifecyclePhase::Starting;
            status.snapshot = None;
            status.launch_error = None;
            status.last_diagnostic = None;
        });

        let tab_router = self.app.tab_router.clone();
        let probe_audio = self
            .benchmark
            .as_ref()
            .is_some_and(|benchmark| benchmark.audio_output_probe);
        let silent_audio = self.benchmark.is_some() && !probe_audio;
        let user_agent_mode = self.app.active_user_agent_mode;
        let memory_budget = self.app.active_memory_budget;
        let (sender, receiver) = mpsc::channel();
        let spawn = std::thread::Builder::new()
            .name(format!("breeze-renderer-launch-{}", id.get()))
            .spawn(move || {
                let result = RendererLaunchOptions::current_executable().and_then(|mut options| {
                    options.user_agent_mode = user_agent_mode;
                    options.memory_budget = memory_budget;
                    options.enable_media = true;
                    options.silent_audio = silent_audio;
                    options.muted_audio = probe_audio;
                    options.browsing_context = BrowsingContextId::new(id.get())
                        .map_err(|error| format!("allocate browsing context: {error}"))?;
                    RendererSession::launch(options)
                });
                if sender.send(result).is_ok()
                    && let Some(window) = tab_router.destination(id)
                {
                    unsafe {
                        PostMessageW(
                            window as Hwnd,
                            WM_APP_RENDERER_LAUNCHED,
                            id.get() as usize,
                            0,
                        );
                    }
                }
            });
        match spawn {
            Ok(_) => {
                if let Some(tab) = self.tabs.get_mut(id) {
                    tab.renderer_launch_receiver = Some(receiver);
                }
            }
            Err(error) => {
                self.record_renderer_launch_failure(
                    id,
                    format!("start renderer launcher: {error}"),
                );
            }
        }
    }

    pub(super) unsafe fn finish_renderer_launch(&mut self, id: TabId) {
        let receiver = self
            .tabs
            .get_mut(id)
            .and_then(|tab| tab.renderer_launch_receiver.take());
        let Some(receiver) = receiver else {
            return;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => {
                if let Some(tab) = self.tabs.get_mut(id) {
                    tab.renderer_launch_receiver = Some(receiver);
                }
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("renderer launcher exited without a result".into())
            }
        };
        let session = match result {
            Ok(session) => session,
            Err(error) => {
                self.record_renderer_launch_failure(id, error);
                return;
            }
        };
        let snapshot = session.snapshot();
        self.watch_renderer_events(id, &session);
        let (title, restarted) = {
            let Some(tab) = self.tabs.get_mut(id) else {
                return;
            };
            let restarted = tab.renderer_started_once;
            tab.renderer_started_once = true;
            tab.renderer_session = Some(session);
            tab.crashed = false;
            tab.incidents
                .record("renderer", format!("ready process {}", snapshot.process_id));
            (tab.title.clone(), restarted)
        };
        self.update_renderer_status(id, &title, |status| {
            if restarted {
                status.restart_count = status.restart_count.saturating_add(1);
            }
            status.phase = RendererLifecyclePhase::Running;
            status.snapshot = Some(snapshot);
            status.launch_error = None;
        });
        if let Err(error) = self.update_renderer_monitor() {
            if let Some(tab) = self.tabs.get_mut(id) {
                tab.renderer_session.take();
            }
            self.record_renderer_launch_failure(id, error);
            return;
        }
        self.submit_pending_renderer_document_for(id);
    }

    pub(super) unsafe fn terminate_renderer_for(&mut self, id: TabId) {
        self.app
            .broadcast_channels
            .borrow_mut()
            .retire_tab(id.get());
        let result = self
            .tabs
            .get_mut(id)
            .and_then(|tab| {
                tab.renderer_work_pending = true;
                tab.renderer_session.as_ref()
            })
            .ok_or_else(|| "renderer is not running".to_string())
            .and_then(RendererSession::terminate);
        match result {
            Ok(()) => {
                if self.tabs.active_id() == id {
                    self.set_status("Terminating the selected renderer process …");
                }
                self.ensure_renderer_monitoring();
            }
            Err(error) => {
                if let Some(tab) = self.tabs.get_mut(id) {
                    tab.renderer_work_pending = false;
                }
                self.set_status(&format!("Could not terminate renderer: {error}"));
            }
        }
    }

    pub(super) fn register_renderer_tab(&self, id: TabId) {
        let title = self
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| tab.title.as_str())
            .unwrap_or("New Tab");
        self.update_renderer_status(id, title, |_| {});
    }

    pub(super) fn remove_renderer_tab(&self, id: TabId) {
        let mut registry = self
            .renderer_registry
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        registry.remove(id.get());
    }

    pub(super) fn update_renderer_tab_title(&self, id: TabId, title: &str) {
        self.update_renderer_status(id, title, |_| {});
    }

    fn update_renderer_status(
        &self,
        id: TabId,
        title: &str,
        update: impl FnOnce(&mut RendererTaskStatus),
    ) {
        let mut registry = self
            .renderer_registry
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        update(registry.renderer_mut(id.get(), title));
    }

    unsafe fn record_renderer_launch_failure(&mut self, id: TabId, error: String) {
        self.retire_database_for_tab(id);
        self.retire_sensors_for_tab(id);
        self.retire_wake_locks_for_tab(id);
        let title = if let Some(tab) = self.tabs.get_mut(id) {
            tab.mark_crashed(format!(
                "Renderer unavailable: {error}. Reload to try again."
            ));
            tab.title.clone()
        } else {
            return;
        };
        self.update_renderer_status(id, &title, |status| {
            status.phase = RendererLifecyclePhase::LaunchFailed;
            status.snapshot = None;
            status.launch_error = Some(error.clone());
        });
        if self.tabs.active_id() == id {
            self.set_status(&format!("Renderer unavailable: {error}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_keeps_renderer_context_rows_independent() {
        let mut registry = RendererTaskRegistry::default();
        registry.renderer_mut(2, "Second tab").restart_count = 3;

        assert_eq!(registry.renderers.len(), 2);
        assert_eq!(registry.renderers[0].context_id, 1);
        assert_eq!(registry.renderers[0].restart_count, 0);
        assert_eq!(registry.renderers[1].context_id, 2);
        assert_eq!(registry.renderers[1].tab_title, "Second tab");
        assert_eq!(registry.renderers[1].restart_count, 3);
    }
}
