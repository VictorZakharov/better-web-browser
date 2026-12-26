//! Rebuilds the native child windows after the page's controls changed.

use super::*;
use better_web_browser::engine::{ControlSpec, dom::NodeId};
use better_web_browser::renderer_protocol::TextSelectionDirection;

/// Text state of an EDIT control that outlives the window showing it.
struct EditState {
    kind: ControlKind,
    html_value: String,
    text: String,
    selection: (u32, u32),
    direction: TextSelectionDirection,
    native_input_sequence: u64,
    renderer_selection_sequence: u64,
}

impl EditState {
    unsafe fn read(control: &PageControlWindow) -> Self {
        let (text, start, end) =
            selection::edit_text_and_selection(control.window, control.spec.kind);
        Self {
            kind: control.spec.kind,
            html_value: control.spec.value.clone(),
            text,
            selection: (start, end),
            direction: control.last_direction,
            native_input_sequence: control.last_native_input_sequence,
            renderer_selection_sequence: control.last_renderer_selection_sequence,
        }
    }

    /// Whether the page still expects the text the user left in the control.
    fn matches(&self, spec: &ControlSpec) -> bool {
        self.html_value == spec.value || self.text == spec.value
    }
}

impl BrowserState {
    pub(in crate::windows_app) unsafe fn recreate_page_controls(
        &mut self,
        retain_current_document: bool,
    ) {
        let focused = if retain_current_document {
            GetFocus()
        } else {
            null_mut()
        };
        let focused_node = self
            .page_controls
            .iter()
            .find(|control| control.window == focused)
            .map(|control| control.spec.node_id);
        let retained_edits = self
            .page_controls
            .iter()
            .filter(|control| retain_current_document && selection::is_text_edit(control.spec.kind))
            .map(|control| (control.spec.node_id, EditState::read(control)))
            .collect::<HashMap<_, _>>();
        self.suppress_page_control_focus = true;
        self.destroy_page_controls();
        if self.surface != Surface::Page {
            self.suppress_page_control_focus = false;
            return;
        }
        let specs = self
            .page_layout
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::Control(spec) if spec.uses_native_window() => Some((**spec).clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        for (index, spec) in specs.into_iter().enumerate() {
            let prior_edit = retained_edits
                .get(&spec.node_id)
                .filter(|old| old.kind == spec.kind);
            if let Some(control) = self.create_page_control(index, spec, prior_edit) {
                self.page_controls.push(control);
            }
        }
        self.sync_page_control_positions();
        self.clip_transparent_page_controls();
        self.apply_pending_text_selections();
        self.restore_page_control_focus(focused_node);
        self.suppress_page_control_focus = false;
        self.position_performance_window();
    }

    unsafe fn restore_page_control_focus(&mut self, focused_node: Option<NodeId>) {
        if let Some(node) = focused_node
            && let Some(control) = self
                .page_controls
                .iter()
                .find(|control| control.spec.node_id == node)
        {
            SetFocus(control.window);
            self.focus = TabFocus::PageControl(node);
        }
    }

    unsafe fn create_page_control(
        &mut self,
        index: usize,
        spec: ControlSpec,
        prior_edit: Option<&EditState>,
    ) -> Option<PageControlWindow> {
        let id = ID_PAGE_CONTROL_BASE + index;
        let retained = prior_edit.filter(|old| old.matches(&spec));
        let edit_value = retained.map_or(spec.value.as_str(), |old| old.text.as_str());
        let (class, style, text) = native_window(&spec, edit_value);
        let window = self.create_control(class, &text, style, id);
        if window.is_null() {
            return None;
        }
        SetWindowSubclass(window, Some(page_control_proc), 1, id);
        let dpi = self.dpi;
        let font = self.dynamic_fonts.get_or_create(&spec.font, dpi);
        SendMessageW(window, WM_SETFONT, font as usize, 1);
        fill_native_window(window, &spec);
        let edit = selection::is_text_edit(spec.kind)
            .then(|| restore_selection(window, spec.kind, retained));
        let brush = CreateSolidBrush(spec.background_color.to_colorref());
        let bubble = self.create_validation_bubble(index, &spec, font as usize);
        let last_native_selection = if edit.is_some() {
            selection::read_edit_selection(window)
        } else {
            (0, 0)
        };
        // A script value change can replace the native text, but it must not
        // make an older renderer selection update look fresh after relayout.
        let sequences = prior_edit.filter(|_| edit.is_some()).map_or((0, 0), |old| {
            (old.native_input_sequence, old.renderer_selection_sequence)
        });
        let (last_text, last_selection) = edit.unwrap_or_default();
        Some(PageControlWindow {
            window,
            spec,
            brush,
            bubble,
            last_text,
            last_selection,
            last_native_selection,
            last_direction: retained.map_or(TextSelectionDirection::None, |old| old.direction),
            last_native_input_sequence: sequences.0,
            last_renderer_selection_sequence: sequences.1,
        })
    }

    /// A reported invalid control gets a browser-owned message bubble.
    /// It is a plain STATIC window: no DOM node, no author styling.
    unsafe fn create_validation_bubble(
        &self,
        index: usize,
        spec: &ControlSpec,
        font: usize,
    ) -> Hwnd {
        if !spec.invalid || spec.validation_message.is_empty() {
            return null_mut();
        }
        let bubble = self.create_control(
            "STATIC",
            &spec.validation_message,
            WS_BORDER,
            ID_VALIDATION_BUBBLE_BASE + index,
        );
        if !bubble.is_null() {
            SendMessageW(bubble, WM_SETFONT, font, 1);
        }
        bubble
    }
}

/// The window class, extra style and initial text for a control.
fn native_window(spec: &ControlSpec, edit_value: &str) -> (&'static str, u32, String) {
    match spec.kind {
        ControlKind::Submit | ControlKind::Button | ControlKind::Reset | ControlKind::File => {
            ("BUTTON", BS_OWNERDRAW | WS_TABSTOP, spec.label.clone())
        }
        ControlKind::Select => (
            "COMBOBOX",
            CBS_DROPDOWNLIST | WS_TABSTOP | WS_VSCROLL,
            String::new(),
        ),
        ControlKind::Password => (
            "EDIT",
            WS_TABSTOP | ES_AUTOHSCROLL | ES_PASSWORD,
            edit_value.to_string(),
        ),
        ControlKind::TextArea => (
            "EDIT",
            WS_TABSTOP | ES_MULTILINE | ES_AUTOVSCROLL,
            selection::native_edit_text(edit_value),
        ),
        _ => ("EDIT", WS_TABSTOP | ES_AUTOHSCROLL, edit_value.to_string()),
    }
}

unsafe fn fill_native_window(window: Hwnd, spec: &ControlSpec) {
    if spec.kind == ControlKind::Select {
        for option in &spec.options {
            let label = wide(&option.label);
            SendMessageW(window, CB_ADDSTRING, 0, label.as_ptr() as isize);
        }
        // -1 is explicit no-selection: leave the combobox unselected.
        if spec.selected_index >= 0 {
            let selected = (spec.selected_index as usize).min(spec.options.len().saturating_sub(1));
            SendMessageW(window, CB_SETCURSEL, selected, 0);
        }
    }
    if !spec.placeholder.is_empty()
        && matches!(
            spec.kind,
            ControlKind::Text | ControlKind::TextArea | ControlKind::Password | ControlKind::Search
        )
    {
        placeholder::install(window, spec);
    }
}

/// Puts back the user's selection. Returns the text and selection the control now reports.
unsafe fn restore_selection(
    window: Hwnd,
    kind: ControlKind,
    retained: Option<&EditState>,
) -> (String, (u32, u32)) {
    if let Some(old) = retained {
        selection::apply_html_selection(
            window,
            kind,
            old.selection.0,
            old.selection.1,
            old.direction == TextSelectionDirection::Backward,
        );
    }
    let (value, start, end) = selection::edit_text_and_selection(window, kind);
    (value, (start, end))
}
