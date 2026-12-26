//! Commands, colours and drawing requests from the window's child controls.

use super::*;

pub(super) unsafe fn dispatch(state: &mut BrowserState, event: WindowMessage) -> Option<Lresult> {
    Some(match event.message {
        WM_GETOBJECT => state
            .handle_accessibility_getobject(event.wparam, event.lparam)
            .unwrap_or_else(|| event.default_result()),
        WM_COMMAND => commands::dispatch(state, event.wparam),
        WM_DRAWITEM => {
            let item = &*(event.lparam as *const DrawItemStruct);
            if draw_button(state, item) {
                1
            } else {
                event.default_result()
            }
        }
        WM_CTLCOLOREDIT if event.lparam as Hwnd == state.controls.address => {
            let dc = event.wparam as Hdc;
            SetTextColor(dc, CHROME_THEME.text);
            SetBkColor(dc, CHROME_THEME.field);
            state.omnibox_brush as Lresult
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => page_control_brush(state, event),
        _ => return None,
    })
}

unsafe fn draw_button(state: &mut BrowserState, item: &DrawItemStruct) -> bool {
    if matches!(
        item.control_id as usize,
        ID_BACK | ID_FORWARD | ID_RELOAD | ID_GO | ID_TASK_MANAGER | ID_READER | ID_OPTIONS
    ) {
        state.paint_chrome_button(item);
        true
    } else if let Some(index) = (item.control_id as usize).checked_sub(ID_PAGE_CONTROL_BASE)
        && index < state.page_controls.len()
    {
        state.paint_page_button(item, index);
        true
    } else {
        false
    }
}

unsafe fn page_control_brush(state: &BrowserState, event: WindowMessage) -> Lresult {
    let control_window = event.lparam as Hwnd;
    if let Some(control) = state
        .page_controls
        .iter()
        .find(|control| control.window == control_window)
    {
        let dc = event.wparam as Hdc;
        SetTextColor(dc, control.spec.text_color.to_colorref());
        SetBkColor(dc, control.spec.background_color.to_colorref());
        control.brush as Lresult
    } else {
        event.default_result()
    }
}
