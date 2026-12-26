//! Messages the browser posts to its own windows.

use super::*;

pub(super) unsafe fn dispatch(state: &mut BrowserState, event: WindowMessage) -> Option<Lresult> {
    let handled = service_event(state, event)
        || chrome_event(state, event)
        || page_control_event(state, event)
        || benchmark_event(state, event);
    handled.then_some(0)
}

unsafe fn service_event(state: &mut BrowserState, event: WindowMessage) -> bool {
    match event.message {
        notifications::shell::WM_APP_NOTIFICATION => {
            state.handle_notification_shell_event(event.wparam as u32, event.lparam as u32);
        }
        geolocation::WM_APP_GEOLOCATION => state.tick_geolocation(),
        media_devices::WM_APP_MEDIA_DEVICES => state.tick_media_devices(),
        capture::WM_APP_CAPTURE => state.tick_capture(),
        WM_APP_ACCESSIBILITY_ACTION => state.dispatch_accessibility_actions(),
        _ => return false,
    }
    true
}

unsafe fn chrome_event(state: &mut BrowserState, event: WindowMessage) -> bool {
    match event.message {
        WM_APP_CHROME_INVALIDATE => {
            let toolbar = Rect {
                left: 0,
                top: 0,
                right: state.chrome.status.right,
                bottom: state.toolbar_height(),
            };
            InvalidateRect(event.window, &toolbar, 0);
            state.refresh_accessibility_chrome();
        }
        WM_APP_TASK_CLOSED => state.task_window = null_mut(),
        WM_APP_TASK_TERMINATE_RENDERER => {
            if let Some(id) = TabId::from_message(event.wparam) {
                state.terminate_renderer_for(id);
            }
        }
        WM_APP_TAB_SEARCH_CLOSED => {
            state.tab_search_window = null_mut();
            state.tab_search_edit = null_mut();
        }
        _ => return false,
    }
    true
}

unsafe fn page_control_event(state: &mut BrowserState, event: WindowMessage) -> bool {
    match event.message {
        WM_APP_PAGE_CONTROL_FOCUS => {
            if !state.suppress_page_control_focus {
                state.route_page_control_focus(event.wparam, event.lparam != 0);
                state.refresh_accessibility_chrome();
            }
        }
        page_controls::WM_APP_PAGE_CONTROL_SELECTION => {
            state.route_page_control_selection(event.wparam, event.lparam as Hwnd);
        }
        _ => return false,
    }
    true
}

unsafe fn benchmark_event(state: &mut BrowserState, event: WindowMessage) -> bool {
    match event.message {
        WM_APP_BENCHMARK_FINISH => state.finish_benchmark(),
        WM_APP_BENCHMARK_NAVIGATE => state.run_benchmark_navigation(),
        WM_APP_BENCHMARK_FILMSTRIP => state.capture_benchmark_filmstrip_frame(event.wparam),
        WM_APP_EARLY_SCROLL_TICK => state.handle_early_scroll_tick(event.wparam),
        _ => return false,
    }
    true
}
