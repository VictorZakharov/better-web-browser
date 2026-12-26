//! Win32 subclass and browser-window message dispatch.

mod application;
mod commands;
mod completions;
mod controls;
mod environment;
mod input;
mod pointer;
mod timers;

use super::tabs::{KeyModifiers, TabId, TabStripHit};
use super::*;
use input::reroute_tab_message;
pub(super) use input::{
    chrome_control_proc, current_page_edit_intent, current_page_edit_selection,
    dispatch_browser_input, page_control_proc,
};
use std::panic::{AssertUnwindSafe, catch_unwind};

pub(super) unsafe extern "system" fn main_window_proc(
    window: Hwnd,
    message: u32,
    wparam: Wparam,
    lparam: Lparam,
) -> Lresult {
    if message == WM_NCCREATE {
        let create = &*(lparam as *const CreateStruct);
        let state = create.create_params as *mut BrowserState;
        let state_ref = &mut *state;
        state_ref.window = window;
        state_ref.app.register_window(window);
        for tab in state_ref.tabs.iter() {
            state_ref.app.tab_router.bind(tab.id, window);
        }
        SetWindowLongPtrW(window, GWLP_USERDATA, state as isize);
        return DefWindowProcW(window, message, wparam, lparam);
    }

    let state_pointer = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut BrowserState;
    if state_pointer.is_null() {
        return DefWindowProcW(window, message, wparam, lparam);
    }
    let state = &mut *state_pointer;

    if matches!(message, WM_CREATE | WM_CLOSE | WM_DESTROY | WM_NCDESTROY) {
        return dispatch_window_message(state_pointer, state, window, message, wparam, lparam);
    }
    match catch_unwind(AssertUnwindSafe(|| {
        dispatch_window_message(state_pointer, state, window, message, wparam, lparam)
    })) {
        Ok(result) => result,
        Err(payload) => {
            let id = if completions::is_tab_completion(message) {
                TabId::from_message(wparam).unwrap_or_else(|| state.tabs.active_id())
            } else {
                state.tabs.active_id()
            };
            state.contain_page_engine_failure(id, super::page_crash::panic_detail(payload));
            0
        }
    }
}

unsafe fn dispatch_window_message(
    state_pointer: *mut BrowserState,
    state: &mut BrowserState,
    window: Hwnd,
    message: u32,
    wparam: Wparam,
    lparam: Lparam,
) -> Lresult {
    let event = WindowMessage {
        window,
        message,
        wparam,
        lparam,
    };
    const GROUPS: [MessageGroup; 6] = [
        environment::dispatch,
        application::dispatch,
        controls::dispatch,
        completions::dispatch,
        pointer::dispatch,
        viewport_event,
    ];
    if let Some(result) = GROUPS.iter().find_map(|dispatch| dispatch(state, event)) {
        return result;
    }
    match message {
        WM_CREATE => {
            state.refresh_display_timing(true);
            if state.create_controls().is_err() {
                return -1;
            }
            state.initialize_accessibility();
            0
        }
        WM_CLOSE => {
            DestroyWindow(window);
            0
        }
        WM_DESTROY => {
            retire_window(state, window);
            0
        }
        WM_NCDESTROY => {
            state.app.unregister_window(window);
            let result = DefWindowProcW(window, message, wparam, lparam);
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            drop(Box::from_raw(state_pointer));
            result
        }
        _ => event.default_result(),
    }
}

/// Answers one kind of message, or returns `None` for the next group.
type MessageGroup = unsafe fn(&mut BrowserState, WindowMessage) -> Option<Lresult>;

unsafe fn viewport_event(state: &mut BrowserState, event: WindowMessage) -> Option<Lresult> {
    match event.message {
        WM_TIMER if timers::dispatch(state, event.wparam) => {}
        WM_PAINT => state.paint(),
        WM_ERASEBKGND => return Some(1),
        WM_VSCROLL => state.handle_scroll((event.wparam & 0xffff) as u16),
        _ => return None,
    }
    Some(0)
}

/// One message as Windows delivered it, for handlers that may defer to the default procedure.
#[derive(Clone, Copy)]
struct WindowMessage {
    window: Hwnd,
    message: u32,
    wparam: Wparam,
    lparam: Lparam,
}

impl WindowMessage {
    unsafe fn default_result(self) -> Lresult {
        DefWindowProcW(self.window, self.message, self.wparam, self.lparam)
    }
}

unsafe fn retire_window(state: &mut BrowserState, window: Hwnd) {
    for tab in state.tabs.iter() {
        state.app.database_worker.retire_tab(tab.id);
        state.app.worker_services.retire_tab(tab.id);
    }
    state.retire_speech_for_window();
    state.retire_notifications_for_window();
    state.retire_permissions_for_window();
    state.retire_credentials_for_window();
    state.retire_hardware_for_window();
    state.retire_geolocation_for_window();
    state.retire_media_devices_for_window();
    state.retire_capture_for_window();
    state.retire_sensors_for_window();
    state.retire_wake_locks_for_window();
    state.release_pointer_lock(false);
    KillTimer(window, ID_PERFORMANCE_MONITOR_TIMER);
    KillTimer(window, ID_SCROLL_ANIMATION_TIMER);
    if !state.tab_search_window.is_null() {
        DestroyWindow(state.tab_search_window);
    }
    if state.app.window_count() == 1 {
        PostQuitMessage(0);
    }
}
