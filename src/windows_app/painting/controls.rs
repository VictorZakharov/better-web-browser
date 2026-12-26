//! Native control content in hidden captures follows its laid-out CSS box.
use super::*;
use crate::windows_app::page_controls::PageControlWindow;
use better_web_browser::engine::ControlSpec;

#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn paint(
    spec: &ControlSpec,
    dynamic_fonts: &mut crate::windows_app::rendering_resources::DynamicFonts,
    page_controls: &[PageControlWindow],
    scroll_y: i32,
    item_dc: Hdc,
    dpi: u32,
    toolbar_height: i32,
    scale: f32,
    content: &Rect,
    benchmark_mode: bool,
) {
    // Checkables are renderer-rasterized ink and have no native EDIT child.
    if spec.kind.is_checkable() {
        return;
    }
    if !benchmark_mode || spec.authored_content {
        return;
    }
    let mut rectangle = screen_rect(spec.rect, scroll_y, toolbar_height, scale);
    if !intersects(&rectangle, content) {
        return;
    }
    let is_button = matches!(
        spec.kind,
        ControlKind::Submit | ControlKind::Button | ControlKind::Reset | ControlKind::File
    );
    if !is_button {
        inset_to_content(spec, scale, &mut rectangle);
    }
    let font = dynamic_fonts.get_or_create(&spec.font, dpi);
    SelectObject(item_dc, font);
    SetTextColor(item_dc, visible_text_color(spec));
    let value = page_controls
        .iter()
        .find(|control| control.spec.node_id == spec.node_id)
        .map_or_else(|| spec.value.clone(), |control| window_text(control.window));
    if value.is_empty() && !is_button && spec.kind != ControlKind::Select {
        SetTextColor(item_dc, spec.placeholder_color.to_colorref());
    }
    let text = displayed_text(spec, value, is_button);
    draw_text_in_rect(
        item_dc,
        &text,
        &mut rectangle,
        DT_VCENTER
            | DT_SINGLELINE
            | DT_END_ELLIPSIS
            | DT_NOPREFIX
            | if is_button { DT_CENTER } else { 0 },
    );
}

fn inset_to_content(spec: &ControlSpec, scale: f32, rectangle: &mut Rect) {
    let [border_top, border_right, border_bottom, border_left] =
        spec.border_width.map(|width| (width * scale).ceil() as i32);
    let [padding_top, padding_right, padding_bottom, padding_left] =
        spec.padding.map(|width| (width * scale).ceil() as i32);
    rectangle.left += border_left + padding_left;
    rectangle.top += border_top + padding_top;
    rectangle.right -= border_right + padding_right;
    rectangle.bottom -= border_bottom + padding_bottom;
}

fn displayed_text(spec: &ControlSpec, value: String, is_button: bool) -> String {
    if !value.is_empty() {
        if spec.kind == ControlKind::Password {
            "•".repeat(value.chars().count())
        } else {
            value
        }
    } else if spec.kind == ControlKind::Select || is_button {
        spec.label.clone()
    } else {
        spec.placeholder.clone()
    }
}

fn visible_text_color(spec: &ControlSpec) -> u32 {
    if spec.text_color.alpha == 0 {
        CHROME_THEME.text
    } else {
        spec.text_color.to_colorref()
    }
}
