//! Native form-control projection, positioning, and renderer input forwarding.

use super::tab_state::TabFocus;
use super::*;
mod changes;
mod creation;
mod placeholder;
mod rounded_clip;
pub(in crate::windows_app) mod selection;
pub(super) use changes::native_controls_changed;
pub(super) use selection::WM_APP_PAGE_CONTROL_SELECTION;

fn single_line_edit_geometry(content_height: i32, font_size: f32, scale: f32) -> (i32, i32) {
    // Win32 single-line EDIT places glyphs at the top of a tall client rect.
    // Keep the editable window close to one text line and center it inside the
    // CSS content box; the surrounding CSS box remains responsible for paint.
    let text_height = (font_size * scale).ceil().max(1.0) as i32;
    let inset = (4.0 * scale).ceil() as i32;
    let edit_height = (text_height + inset).clamp(1, content_height.max(1));
    ((content_height - edit_height).max(0) / 2, edit_height)
}

pub(super) struct PageControlWindow {
    pub(super) window: Hwnd,
    pub(super) spec: better_web_browser::engine::ControlSpec,
    pub(super) brush: Hbrush,
    /// Browser-owned validation bubble for interactively reported errors.
    pub(super) bubble: Hwnd,
    pub(super) last_text: String,
    pub(super) last_selection: (u32, u32),
    pub(super) last_native_selection: (u32, u32),
    pub(super) last_direction: better_web_browser::renderer_protocol::TextSelectionDirection,
    pub(super) last_native_input_sequence: u64,
    pub(super) last_renderer_selection_sequence: u64,
}

impl Drop for PageControlWindow {
    fn drop(&mut self) {
        unsafe {
            if !self.window.is_null() && IsWindow(self.window) != 0 {
                DestroyWindow(self.window);
            }
            if !self.bubble.is_null() && IsWindow(self.bubble) != 0 {
                DestroyWindow(self.bubble);
            }
            if !self.brush.is_null() {
                DeleteObject(self.brush);
            }
        }
    }
}

impl BrowserState {
    pub(super) unsafe fn destroy_page_controls(&mut self) {
        self.page_controls.clear();
    }

    pub(super) unsafe fn sync_page_control_positions(&self) {
        if self.processing_background_tab {
            for control in &self.page_controls {
                ShowWindow(control.window, SW_HIDE);
                if !control.bubble.is_null() {
                    ShowWindow(control.bubble, SW_HIDE);
                }
            }
            return;
        }
        let viewport_height = self.viewport_height();
        let toolbar_height = self.toolbar_height();
        let scale = self.page_scale();
        for control in &self.page_controls {
            let rect = control.spec.rect;
            let full_screen_y = toolbar_height + (rect.y * scale).round() as i32 - self.scroll_y;
            let full_height = (rect.height * scale).ceil().max(1.0) as i32;
            let visible = full_screen_y + full_height >= toolbar_height
                && full_screen_y <= toolbar_height + viewport_height;
            if visible {
                let is_button = matches!(
                    control.spec.kind,
                    ControlKind::Submit
                        | ControlKind::Button
                        | ControlKind::Reset
                        | ControlKind::File
                );
                let [border_top, border_right, border_bottom, border_left] =
                    control.spec.border_width;
                let [padding_top, padding_right, padding_bottom, padding_left] =
                    control.spec.padding;
                let (left_inset, top_inset, right_inset, bottom_inset) = if is_button {
                    (0.0, 0.0, 0.0, 0.0)
                } else {
                    (
                        border_left + padding_left,
                        border_top + padding_top,
                        border_right + padding_right,
                        border_bottom + padding_bottom,
                    )
                };
                let x = ((rect.x + left_inset) * scale).round() as i32;
                let y = full_screen_y + (top_inset * scale).round() as i32;
                let width =
                    ((rect.width - left_inset - right_inset).max(1.0) * scale).ceil() as i32;
                let height =
                    ((rect.height - top_inset - bottom_inset).max(1.0) * scale).ceil() as i32;
                let (edit_offset, native_text_height) = if matches!(
                    control.spec.kind,
                    ControlKind::Text | ControlKind::Password | ControlKind::Search
                ) {
                    single_line_edit_geometry(height, control.spec.font.size, scale)
                } else {
                    (0, height)
                };
                let native_height = if control.spec.kind == ControlKind::Select {
                    native_text_height + self.scale(220)
                } else {
                    native_text_height
                };
                MoveWindow(control.window, x, y + edit_offset, width, native_height, 1);
                ShowWindow(control.window, SW_SHOW);
                self.sync_validation_bubble(control, x, y, width, height, true);
            } else {
                ShowWindow(control.window, SW_HIDE);
                self.sync_validation_bubble(control, 0, 0, 0, 0, false);
            }
        }
    }

    /// Positions (or hides) the validation bubble under its control.
    unsafe fn sync_validation_bubble(
        &self,
        control: &PageControlWindow,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        visible: bool,
    ) {
        if control.bubble.is_null() {
            return;
        }
        if !visible {
            ShowWindow(control.bubble, SW_HIDE);
            return;
        }
        // Rough single-line estimate, never narrower than the control itself.
        let scale = self.page_scale();
        let estimate =
            (control.spec.validation_message.chars().count() as f32 * 7.0 + 16.0).min(320.0);
        let bubble_width = ((estimate.max(width as f32 / scale) * scale).ceil() as i32).max(40);
        let bubble_height = (22.0 * scale).ceil() as i32;
        MoveWindow(
            control.bubble,
            x,
            y + height + (4.0 * scale).round() as i32,
            bubble_width,
            bubble_height,
            1,
        );
        ShowWindow(control.bubble, SW_SHOW);
    }

    pub(super) unsafe fn activate_page_control(&mut self, id: usize, notification: usize) {
        if self.suppress_page_control_edit && notification == EN_CHANGE {
            return;
        }
        let Some(index) = id.checked_sub(ID_PAGE_CONTROL_BASE) else {
            return;
        };
        let Some(kind) = self
            .page_controls
            .get(index)
            .map(|control| control.spec.kind)
        else {
            return;
        };
        match kind {
            ControlKind::Text
            | ControlKind::TextArea
            | ControlKind::Password
            | ControlKind::Search
                if notification == EN_CHANGE =>
            {
                self.route_page_control_text(index)
            }
            ControlKind::Select if notification == CBN_SELCHANGE => {
                self.route_page_control_text(index)
            }
            ControlKind::Submit | ControlKind::Button | ControlKind::Reset | ControlKind::File
                if notification == BN_CLICKED =>
            {
                self.route_page_control_activation(index)
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod placement_tests {
    use super::single_line_edit_geometry;

    #[test]
    fn tall_single_line_edit_centers_within_css_content_height() {
        assert_eq!(single_line_edit_geometry(50, 16.0, 1.25), (12, 25));
        assert_eq!(single_line_edit_geometry(20, 16.0, 1.0), (0, 20));
    }
}
