pub(in crate::windows_app) mod affine;
mod backbuffer;
mod background;
mod clip;
mod controls;
mod crash;
mod groups;
mod images;
mod masking;
mod opacity;
mod page;
pub(in crate::windows_app) mod profile;
mod solid;
mod visibility;

use super::paint_primitives::{
    draw_text_in_rect, fill_color_rect, fill_color_shape, intersects, paint_alpha_bitmap_from_dc,
    paint_background_image, paint_border_colors, screen_rect,
};
use super::platform::*;
use super::rendering_resources::Fonts;
use super::tab_state::BrowserTab;
use super::{BrowserState, DrawItem, Surface, rgb, wide_without_null, window_text};
use better_web_browser::engine::{ControlKind, DisplayItem};
use crash::paint_crash_page;
use page::{PagePainter, PageView};
use std::ptr::null_mut;
use std::time::Instant;

impl BrowserState {
    pub(super) unsafe fn paint_surface(&mut self, dc: Hdc, client: &Rect, dirty: &Rect) {
        self.retire_unused_gpu_compositor();
        let gpu_content = self.gpu_content_active();
        let toolbar_height = self.toolbar_height();
        let scale = self.page_scale();
        let dpi = self.dpi;
        let benchmark_mode = self.benchmark.is_some();
        let content_brush = self.content_brush;
        let fonts = self.fonts.as_ref();
        let content = Rect {
            left: 0,
            top: toolbar_height,
            right: client.right,
            bottom: (client.bottom - self.status_height()).max(toolbar_height),
        };
        let tab = self.tabs.active_mut();
        if tab.crashed {
            paint_crash_page(dc, &content, content_brush, fonts, &tab.status_text, scale);
            self.paint_chrome(dc, client);
            return;
        }
        fill_page_background(dc, tab, &content, content_brush);
        SetBkMode(dc, TRANSPARENT);
        let saved_dc = SaveDC(dc);
        IntersectClipRect(dc, content.left, content.top, content.right, content.bottom);
        let glyph_source_dc = CreateCompatibleDC(dc);
        match tab.surface {
            Surface::Page if gpu_content => {}
            Surface::Page => {
                let view = PageView {
                    scroll_y: tab.scroll_y,
                    toolbar_height,
                    scale,
                    content: &content,
                    dirty,
                };
                PagePainter::new(tab, view, glyph_source_dc, fonts, dpi, benchmark_mode).paint(dc);
            }
            Surface::Reader => {
                if let Some(fonts) = fonts {
                    let top = toolbar_height - tab.scroll_y;
                    paint_reader_items(dc, &tab.draw_items, fonts, top, &content);
                }
            }
        }
        if !glyph_source_dc.is_null() {
            DeleteDC(glyph_source_dc);
        }
        if saved_dc != 0 {
            RestoreDC(dc, saved_dc);
        }
        self.paint_chrome(dc, client);
    }

    unsafe fn retire_unused_gpu_compositor(&mut self) {
        if self.surface != Surface::Page || self.crashed {
            self.suspend_gpu_canvas();
        }
        if self
            .gpu_compositor
            .as_ref()
            .is_some_and(|compositor| !compositor.belongs_to(self.navigation.active_document()))
        {
            self.gpu_compositor = None;
        }
    }
}

unsafe fn paint_reader_items(dc: Hdc, items: &[DrawItem], fonts: &Fonts, top: i32, content: &Rect) {
    for item in items {
        let screen_y = top + item.y;
        if screen_y + item.height < content.top || screen_y > content.bottom {
            continue;
        }
        SelectObject(dc, fonts.get(item.font));
        SetTextColor(dc, item.color);
        let text = wide_without_null(&item.text);
        TextOutW(dc, item.x, screen_y, text.as_ptr(), text.len() as i32);
    }
}

unsafe fn fill_page_background(dc: Hdc, tab: &BrowserTab, content: &Rect, content_brush: Hbrush) {
    match tab.surface {
        Surface::Page if tab.page_layout.background.alpha != 0 => {
            fill_color_rect(dc, content, tab.page_layout.background.to_colorref())
        }
        _ => {
            FillRect(dc, content, content_brush);
        }
    }
}
