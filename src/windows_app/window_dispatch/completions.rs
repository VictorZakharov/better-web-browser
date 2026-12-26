//! Document and renderer completions follow their tab across window transfers.

use super::super::renderer_lifecycle::notifications::WM_APP_RENDERER_EVENTS;
use super::*;

pub(super) fn is_tab_completion(message: u32) -> bool {
    matches!(
        message,
        WM_APP_PAGE_LOADED
            | WM_APP_RENDERER_LAUNCHED
            | WM_APP_RENDERER_FETCH_COMPLETE
            | WM_APP_RENDERER_EVENTS
    )
}

pub(super) unsafe fn dispatch(state: &mut BrowserState, event: WindowMessage) -> Option<Lresult> {
    match event.message {
        WM_APP_PAGE_LOADED => {
            if let Some((id, message)) = take_payload::<LoadMessage>(state, event) {
                state.route_navigation_message(id, *message);
            }
        }
        WM_APP_RENDERER_FETCH_COMPLETE => {
            if let Some((id, completion)) =
                take_payload::<renderer_fetch::RendererFetchCompletion>(state, event)
            {
                state.route_renderer_fetch_completion(id, *completion);
            }
        }
        WM_APP_RENDERER_LAUNCHED => {
            if let Some(id) = arrived_tab(state, event)
                && state.tabs.contains(id)
            {
                state.finish_renderer_launch(id);
            }
        }
        WM_APP_RENDERER_EVENTS => {
            if let Some(id) = arrived_tab(state, event) {
                state.renderer_events_ready(id, event.lparam as u64);
            }
        }
        _ => return None,
    }
    Some(0)
}

/// Names the completed tab, unless the message moved on to the tab's new window.
unsafe fn arrived_tab(state: &BrowserState, event: WindowMessage) -> Option<TabId> {
    TabId::from_message(event.wparam)
        .filter(|id| !reroute_tab_message(state, *id, event.message, event.wparam, event.lparam))
}

/// Takes ownership of the boxed payload unless the message moved on to the tab's new window.
/// A payload whose tab is gone is dropped here.
unsafe fn take_payload<T>(state: &BrowserState, event: WindowMessage) -> Option<(TabId, Box<T>)> {
    let id = TabId::from_message(event.wparam);
    if id.is_some() && arrived_tab(state, event).is_none() {
        return None;
    }
    let payload = Box::from_raw(event.lparam as *mut T);
    id.filter(|id| state.tabs.contains(*id))
        .map(|id| (id, payload))
}
