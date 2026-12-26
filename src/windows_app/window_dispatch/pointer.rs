//! Mouse messages: tab strip first, then page content, then the default procedure.

use super::*;
use better_web_browser::renderer_protocol::{PointerButton, PointerPhase};

pub(super) unsafe fn dispatch(state: &mut BrowserState, event: WindowMessage) -> Option<Lresult> {
    let handled = match event.message {
        WM_MOUSEWHEEL => {
            wheel(state, event);
            true
        }
        WM_MOUSEMOVE => pointer_moved(state, event),
        WM_MOUSELEAVE => {
            state.reset_pointer_cursor();
            true
        }
        WM_CANCELMODE | WM_CAPTURECHANGED => {
            state.cancel_tab_pointer();
            state.exit_pointer_lock();
            true
        }
        _ => button_event(state, event)?,
    };
    Some(if handled { 0 } else { event.default_result() })
}

/// Reports whether a button message was handled, or `None` for other messages.
unsafe fn button_event(state: &mut BrowserState, event: WindowMessage) -> Option<bool> {
    Some(match event.message {
        WM_LBUTTONDOWN => primary_pressed(state, event),
        WM_MBUTTONDOWN => route(state, event, PointerPhase::Down, PointerButton::Middle),
        WM_RBUTTONDOWN => route(state, event, PointerPhase::Down, PointerButton::Secondary),
        WM_LBUTTONUP => {
            primary_released(state, event);
            true
        }
        WM_MBUTTONUP => {
            middle_released(state, event);
            true
        }
        WM_RBUTTONUP => route(state, event, PointerPhase::Up, PointerButton::Secondary),
        _ => return None,
    })
}

fn client_point(lparam: Lparam) -> Point {
    Point {
        x: (lparam as u16) as i16 as i32,
        y: ((lparam >> 16) as u16) as i16 as i32,
    }
}

unsafe fn route(
    state: &mut BrowserState,
    event: WindowMessage,
    phase: PointerPhase,
    button: PointerButton,
) -> bool {
    let Point { x, y } = client_point(event.lparam);
    state.route_content_pointer(x, y, phase, button, event.wparam)
}

unsafe fn wheel(state: &mut BrowserState, event: WindowMessage) {
    let delta = ((event.wparam >> 16) as u16) as i16 as i32;
    if state
        .route_content_wheel(delta, event.wparam, event.lparam)
        .allows_viewport_fallback()
    {
        state.queue_wheel_scroll(delta);
    }
}

unsafe fn pointer_moved(state: &mut BrowserState, event: WindowMessage) -> bool {
    let point = client_point(event.lparam);
    state.update_tab_hover(point);
    state.track_pointer_leave();
    let over_tab_strip = state.update_tab_pointer(point);
    if over_tab_strip {
        state.reset_pointer_cursor();
    }
    over_tab_strip
        || state.update_reader_pointer_cursor(point)
        || route(state, event, PointerPhase::Move, PointerButton::None)
}

unsafe fn primary_pressed(state: &mut BrowserState, event: WindowMessage) -> bool {
    let modifiers = KeyModifiers {
        control: event.wparam & MK_CONTROL != 0,
        shift: event.wparam & MK_SHIFT != 0,
        alt: GetKeyState(VK_MENU) < 0,
    };
    if state.begin_tab_pointer(client_point(event.lparam), modifiers) {
        return true;
    }
    let routed = route(state, event, PointerPhase::Down, PointerButton::Primary);
    if routed {
        SetFocus(event.window);
    }
    routed
}

unsafe fn primary_released(state: &mut BrowserState, event: WindowMessage) {
    let Point { x, y } = client_point(event.lparam);
    if state.toggle_performance_at(x, y) || state.finish_tab_pointer(Point { x, y }) {
        return;
    }
    if !state.handle_tab_strip_click(x, y)
        && !route(state, event, PointerPhase::Up, PointerButton::Primary)
    {
        state.click_content(x, y, event.wparam & MK_CONTROL != 0);
    }
}

unsafe fn middle_released(state: &mut BrowserState, event: WindowMessage) {
    let Point { x, y } = client_point(event.lparam);
    let mut client: Rect = std::mem::zeroed();
    GetClientRect(event.window, &mut client);
    match state.tab_strip_layout(client.right).hit_test(x, y) {
        Some(TabStripHit::Activate(id) | TabStripHit::Close(id)) => state.close_tab(id),
        Some(TabStripHit::NewTab) => state.new_tab(),
        Some(TabStripHit::SearchTabs) => state.toggle_tab_search(),
        None => {
            if !route(state, event, PointerPhase::Up, PointerButton::Middle) {
                state.click_content(x, y, true);
            }
        }
    }
}
