//! Renderer readiness wakes; health polling remains a fallback, not task delivery.

use super::*;

pub(in crate::windows_app) const WM_APP_RENDERER_EVENTS: u32 = WM_APP + 18;
pub(super) const EVENTS_PER_TURN: usize = 32;

impl BrowserState {
    pub(in crate::windows_app) fn watch_storage_events(
        &self,
        id: TabId,
        session: &RendererSession,
        subscription: &better_web_browser::storage::StorageSubscription,
    ) {
        let router = self.app.tab_router.clone();
        let session_id = session.snapshot().session_id;
        subscription.set_notifier(move || {
            if let Some(window) = router.destination(id) {
                unsafe {
                    PostMessageW(
                        window as Hwnd,
                        WM_APP_RENDERER_EVENTS,
                        id.get() as usize,
                        session_id as isize,
                    );
                }
            }
        });
    }
    pub(super) fn watch_renderer_events(&self, id: TabId, session: &RendererSession) {
        let router = self.app.tab_router.clone();
        let session_id = session.snapshot().session_id;
        session.set_event_notifier(move || {
            if let Some(window) = router.destination(id) {
                // No pointer payload: a queued wake remains safe after tab closure,
                // detachment or renderer replacement. Failed posting is covered by
                // the health timer; do not block the broker or spin retrying.
                unsafe {
                    PostMessageW(
                        window as Hwnd,
                        WM_APP_RENDERER_EVENTS,
                        id.get() as usize,
                        session_id as isize,
                    );
                }
            }
        });
    }

    /// Whether a turn left output that can be handled now, and the session it came from.
    fn waiting_output(&self) -> Option<(TabId, u64)> {
        self.tabs.iter().find_map(|tab| {
            let session = tab.renderer_session.as_ref()?;
            super::turn_budget::can_continue(
                tab.deferred_renderer_events.front(),
                session.pending_events(),
            )
            .then(|| (tab.id, session.snapshot().session_id))
        })
    }

    pub(in crate::windows_app) unsafe fn renderer_events_ready(
        &mut self,
        id: TabId,
        session_id: u64,
    ) {
        let current = self.tabs.get_mut(id).is_some_and(|tab| {
            tab.renderer_session
                .as_ref()
                .is_some_and(|session| session.snapshot().session_id == session_id)
        });
        if current {
            self.poll_renderer(id);
            // A backlogged batch continues when the message queue is empty
            // (`continue_waiting_output`), with the 16 ms monitor timer as a fallback. Posting
            // a continuation from here would starve native input and paint:
            // https://learn.microsoft.com/windows/win32/winmsg/about-messages-and-message-queues
            self.ensure_renderer_monitoring();
        }
    }
}

/// Wakes a window whose last renderer turn left output behind. Output that arrives during a turn
/// posts no wake of its own, and a reply left to the monitor timer costs the page two frames.
/// Call only with an empty message queue: input, paint and timers have then had their turn.
pub(in crate::windows_app) unsafe fn continue_waiting_output(app: &BrowserApplication) -> bool {
    let mut posted = false;
    for window in app.window_handles() {
        let waiting = app
            .state_pointer(window)
            .and_then(|state| (*state).waiting_output());
        if let Some((id, session_id)) = waiting {
            posted |= PostMessageW(
                window,
                WM_APP_RENDERER_EVENTS,
                id.get() as usize,
                session_id as isize,
            ) != 0;
        }
    }
    posted
}
