//! Replays the visible part of a page's display list with GDI.

use super::clip::ClipStack;
use super::groups::PaintGroups;
use super::*;
use crate::windows_app::page_controls::PageControlWindow;
use crate::windows_app::paint_index::PaintIndex;
use crate::windows_app::rendering_resources::{DynamicFonts, Fonts, GlyphBitmaps, ImageBitmaps};
use crate::windows_app::tab_state::BrowserTab;
use better_web_browser::engine::{DecodedImage, PositionedGlyph, RectF};
use better_web_browser::renderer_protocol::PresentedGlyphRaster;
use std::collections::HashMap;

/// Where the page is on screen, and which part of it Windows asked for.
#[derive(Clone, Copy)]
pub(super) struct PageView<'a> {
    pub(super) scroll_y: i32,
    pub(super) toolbar_height: i32,
    pub(super) scale: f32,
    pub(super) content: &'a Rect,
    pub(super) dirty: &'a Rect,
}

impl PageView<'_> {
    #[inline]
    pub(super) fn screen_rect(&self, rect: RectF) -> Rect {
        screen_rect(rect, self.scroll_y, self.toolbar_height, self.scale)
    }
}

pub(super) struct PagePainter<'a> {
    items: &'a [DisplayItem],
    index: &'a PaintIndex,
    images: &'a HashMap<String, DecodedImage>,
    glyphs: &'a HashMap<u32, PresentedGlyphRaster>,
    controls: &'a [PageControlWindow],
    image_bitmaps: &'a mut ImageBitmaps,
    glyph_bitmaps: &'a mut GlyphBitmaps,
    dynamic_fonts: &'a mut DynamicFonts,
    /// The built-in `browser.local` document is trusted browser UI and
    /// still uses the native UI fallback. Remote documents always have
    /// an active renderer identity and can only paint validated glyphs.
    native_text: bool,
    view: PageView<'a>,
    source_dc: Hdc,
    fonts: Option<&'a Fonts>,
    dpi: u32,
    benchmark_mode: bool,
}

/// A text item whose glyphs are about to be blended.
struct GlyphText<'a> {
    dc: Hdc,
    rect: &'a RectF,
    glyphs: &'a [PositionedGlyph],
    tint: [u8; 4],
}

impl<'a> PagePainter<'a> {
    pub(super) fn new(
        tab: &'a mut BrowserTab,
        view: PageView<'a>,
        source_dc: Hdc,
        fonts: Option<&'a Fonts>,
        dpi: u32,
        benchmark_mode: bool,
    ) -> Self {
        Self {
            items: &tab.page_layout.items,
            index: &tab.paint_index,
            images: &tab.presented_images,
            glyphs: &tab.presented_glyphs,
            controls: &tab.page_controls,
            image_bitmaps: &mut tab.image_bitmaps,
            glyph_bitmaps: &mut tab.glyph_bitmaps,
            dynamic_fonts: &mut tab.dynamic_fonts,
            native_text: tab.navigation.active_document().is_none(),
            view,
            source_dc,
            fonts,
            dpi,
            benchmark_mode,
        }
    }

    pub(super) unsafe fn paint(mut self, dc: Hdc) {
        let view = self.view;
        let dirty_content_top = (view.dirty.top - view.toolbar_height).max(0);
        let dirty_content_bottom = (view.dirty.bottom - view.toolbar_height).max(0);
        let visible_top = (view.scroll_y + dirty_content_top) as f32 / view.scale;
        let visible_bottom = (view.scroll_y + dirty_content_bottom) as f32 / view.scale;
        let mut paint_groups = PaintGroups::default();
        let mut clip_stack = ClipStack::default();
        let (items, index) = (self.items, self.index);
        for range in index.visible_ranges(visible_top, visible_bottom) {
            let mut indexes = range.clone();
            while let Some(position) = indexes.next() {
                let item = &items[position];
                if let DisplayItem::BeginClip { bounds } = item
                    && let Some(end) = self.hidden_clip_end(paint_groups.dc(dc), *bounds, position)
                    && end < range.end
                {
                    indexes.start = end + 1;
                    continue;
                }
                let _timing = profile::ItemTiming::start(item);
                if paint_groups.handle(
                    item,
                    dc,
                    self.images,
                    view.scroll_y,
                    view.toolbar_height,
                    view.scale,
                    view.content,
                    view.dirty,
                ) {
                    continue;
                }
                self.paint_item(item, paint_groups.dc(dc), &mut clip_stack);
            }
        }
    }

    /// Finds the end of a clip that hides its whole subtree.
    ///
    /// A clip excludes every descendant when its own bounds miss the current native update
    /// region. Skipping the balanced subtree avoids hundreds of GDI clip states on long pages.
    unsafe fn hidden_clip_end(&self, dc: Hdc, bounds: RectF, position: usize) -> Option<usize> {
        if visibility::drawable(dc, self.view.screen_rect(bounds)) {
            return None;
        }
        self.index.matching_clip_end(position)
    }

    unsafe fn paint_item(&mut self, item: &DisplayItem, item_dc: Hdc, clip_stack: &mut ClipStack) {
        let PageView {
            scroll_y,
            toolbar_height,
            scale,
            content,
            dirty,
        } = self.view;
        match item {
            DisplayItem::NodeBoundary { .. }
            | DisplayItem::PaintBoundary { .. }
            | DisplayItem::CssGradient { .. }
            | DisplayItem::CssBoxShadow { .. }
            | DisplayItem::BeginCssMask { .. }
            | DisplayItem::EmbeddedFrame { .. } => {}
            DisplayItem::BeginOpacity { .. }
            | DisplayItem::BeginTransform { .. }
            | DisplayItem::EndTransform { .. }
            | DisplayItem::EndOpacity { .. }
            | DisplayItem::BeginMask { .. }
            | DisplayItem::EndMask { .. } => unreachable!("handled paint group"),
            DisplayItem::BeginClip { .. } | DisplayItem::EndClip { .. } => {
                clip_stack.handle(item, item_dc, scroll_y, toolbar_height, scale);
            }
            DisplayItem::SolidRect {
                rect,
                color,
                radius,
            } => {
                solid::paint(
                    item_dc,
                    *rect,
                    *color,
                    *radius,
                    scroll_y,
                    toolbar_height,
                    scale,
                    content,
                    dirty,
                );
            }
            DisplayItem::BorderRect { .. } => self.paint_border(item, item_dc),
            DisplayItem::Text { .. } => self.paint_text(item, item_dc),
            DisplayItem::Image { .. } => images::paint(
                item,
                item_dc,
                self.source_dc,
                self.images,
                self.image_bitmaps,
                scroll_y,
                toolbar_height,
                scale,
                &affine::local_content(item_dc, *content),
                self.fonts,
            ),
            DisplayItem::BackgroundImage { .. } => background::paint(
                item,
                item_dc,
                self.source_dc,
                self.images,
                self.image_bitmaps,
                scroll_y,
                toolbar_height,
                scale,
                &affine::local_content(item_dc, *content),
            ),
            DisplayItem::Control(spec) => controls::paint(
                spec,
                self.dynamic_fonts,
                self.controls,
                scroll_y,
                item_dc,
                self.dpi,
                toolbar_height,
                scale,
                &affine::local_content(item_dc, *content),
                self.benchmark_mode,
            ),
        }
    }

    unsafe fn paint_border(&self, item: &DisplayItem, dc: Hdc) {
        let DisplayItem::BorderRect {
            rect,
            widths,
            colors,
            radius,
        } = item
        else {
            return;
        };
        let scale = self.view.scale;
        let rectangle = self.view.screen_rect(*rect);
        if intersects(&affine::device_bounds(dc, rectangle), self.view.content) {
            paint_border_colors(
                dc,
                &rectangle,
                widths.map(|width| width * scale),
                *colors,
                *radius * scale,
            );
        }
    }

    unsafe fn paint_text(&mut self, item: &DisplayItem, dc: Hdc) {
        let DisplayItem::Text {
            rect,
            text,
            font,
            color,
            raster_run_id,
            glyphs,
            ..
        } = item
        else {
            return;
        };
        let view = self.view;
        if !intersects(
            &affine::device_bounds(dc, view.screen_rect(*rect)),
            view.content,
        ) {
            return;
        }
        if glyphs.is_empty() && self.native_text {
            let screen_y =
                view.toolbar_height + (rect.y * view.scale).round() as i32 - view.scroll_y;
            let font_handle = self.dynamic_fonts.get_or_create(font, self.dpi);
            SelectObject(dc, font_handle);
            SetTextColor(dc, color.to_colorref());
            let text = wide_without_null(text);
            TextOutW(
                dc,
                (rect.x * view.scale).round() as i32,
                screen_y,
                text.as_ptr(),
                text.len() as i32,
            );
            return;
        }
        let text = GlyphText {
            dc,
            rect,
            glyphs,
            tint: [color.red, color.green, color.blue, color.alpha],
        };
        if !self.paint_glyph_run(&text, *raster_run_id) {
            self.paint_glyphs(&text);
        }
    }

    /// Blends the whole run from its cached bitmap. Returns `false` when the run has none.
    unsafe fn paint_glyph_run(&mut self, text: &GlyphText<'_>, raster_run_id: u64) -> bool {
        let view = self.view;
        let Some(run) = self.glyph_bitmaps.get_or_create_run(
            raster_run_id,
            text.glyphs,
            self.glyphs,
            text.tint,
            view.scale,
            text.dc,
        ) else {
            return false;
        };
        let destination =
            run.destination_rect(*text.rect, view.scroll_y, view.toolbar_height, view.scale);
        if intersects(&affine::device_bounds(text.dc, destination), view.content) {
            paint_alpha_bitmap_from_dc(
                text.dc,
                self.source_dc,
                run.bitmap,
                run.source_width,
                run.source_height,
                &destination,
            );
        }
        true
    }

    unsafe fn paint_glyphs(&mut self, text: &GlyphText<'_>) {
        for glyph in text.glyphs {
            let Some(resource) = self.glyphs.get(&glyph.raster_id) else {
                continue;
            };
            if resource.color != glyph.color {
                continue;
            }
            let destination = self.view.screen_rect(RectF {
                x: text.rect.x + glyph.x,
                y: text.rect.y + glyph.y,
                width: glyph.width,
                height: glyph.height,
            });
            if !intersects(
                &affine::device_bounds(text.dc, destination),
                self.view.content,
            ) {
                continue;
            }
            let bitmap = self.glyph_bitmaps.get_or_create(
                resource.id,
                &resource.image,
                (!resource.color).then_some(text.tint),
                text.dc,
            );
            if !bitmap.is_null() {
                paint_alpha_bitmap_from_dc(
                    text.dc,
                    self.source_dc,
                    bitmap,
                    resource.image.width,
                    resource.image.height,
                    &destination,
                );
            }
        }
    }
}
