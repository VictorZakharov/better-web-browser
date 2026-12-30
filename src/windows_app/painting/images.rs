//! Image admission, sparse/opaque dispatch and item-local clipping.
use super::*;
use crate::windows_app::paint_primitives::{image_rect, paint_alpha_image};
use crate::windows_app::rendering_resources::{Fonts, ImageBitmaps};
use better_web_browser::engine::DecodedImage;
use std::collections::HashMap;
mod reflected;
#[cfg(test)]
mod tests;

#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn paint(
    item: &DisplayItem,
    dc: Hdc,
    source_dc: Hdc,
    images: &HashMap<String, DecodedImage>,
    bitmaps: &mut ImageBitmaps,
    scroll_y: i32,
    toolbar_height: i32,
    scale: f32,
    content: &Rect,
    fonts: Option<&Fonts>,
) {
    let DisplayItem::Image {
        rect,
        clip,
        url,
        alt,
        tint,
        ..
    } = item
    else {
        return;
    };
    let view = PageView {
        scroll_y,
        toolbar_height,
        scale,
        content,
        dirty: content,
    };
    let visible = clip.unwrap_or(*rect);
    if !intersects(&view.screen_rect(visible), content) {
        return;
    }
    let saved = clip.map(|bounds| clip_to(dc, view.screen_rect(bounds)));
    if saved == Some(0) {
        return;
    }
    if super::visibility::drawable(dc, view.screen_rect(*rect)) {
        let screen_y = toolbar_height + (rect.y * scale).round() as i32 - scroll_y;
        if let Some(image) = images.get(url) {
            let painter = BitmapPainter {
                dc,
                source_dc,
                url,
                image,
                bitmaps,
            };
            let destination = image_rect(*rect, screen_y, scale);
            match tint {
                Some(color) => painter.paint_tinted(
                    [color.red, color.green, color.blue, color.alpha],
                    destination,
                ),
                None => painter.paint_plain(destination),
            }
        } else if !alt.is_empty()
            && let Some(fonts) = fonts
        {
            SelectObject(dc, fonts.body);
            paint_alternative_text(dc, alt, view.screen_rect(*rect));
        }
    }
    if let Some(saved) = saved {
        RestoreDC(dc, saved);
    }
}

/// Draws an image's alternative text inside the box reserved for the image. The box keeps the
/// image's size, so a small picture's long text must not run over what follows it.
/// https://html.spec.whatwg.org/multipage/rendering.html#images-3
unsafe fn paint_alternative_text(dc: Hdc, alt: &str, region: Rect) {
    let saved = clip_to(dc, region);
    if saved == 0 {
        return;
    }
    SetTextColor(dc, rgb(70, 70, 70));
    let alt = wide_without_null(alt);
    TextOutW(dc, region.left, region.top, alt.as_ptr(), alt.len() as i32);
    RestoreDC(dc, saved);
}

/// Saves the device state and clips to `region`. Returns 0 when the state could not be saved.
unsafe fn clip_to(dc: Hdc, region: Rect) -> i32 {
    let saved = SaveDC(dc);
    if saved != 0 && !super::affine::clip_rect(dc, region) {
        IntersectClipRect(dc, 0, 0, 0, 0);
    }
    saved
}

fn timing_label(url: &str) -> &'static str {
    if url.starts_with("breeze-css-paint:") {
        "css-paint"
    } else if url.starts_with("breeze-internal:canvas:") {
        "canvas"
    } else {
        "image"
    }
}

struct BitmapPainter<'a> {
    dc: Hdc,
    source_dc: Hdc,
    url: &'a str,
    image: &'a DecodedImage,
    bitmaps: &'a mut ImageBitmaps,
}

impl BitmapPainter<'_> {
    unsafe fn start_timing(&self, destination: Rect, opaque: bool) -> profile::ImageTiming {
        profile::ImageTiming::native(
            [self.image.width, self.image.height],
            self.dc,
            destination,
            opaque,
            timing_label(self.url),
        )
    }

    unsafe fn paint_tinted(self, tint: [u8; 4], destination: Rect) {
        let bitmap = self
            .bitmaps
            .get_or_create_tinted(self.url, self.image, tint, self.dc);
        if bitmap.is_null() {
            return;
        }
        let _timing = self.start_timing(destination, false);
        paint_alpha_image(
            self.dc,
            self.source_dc,
            bitmap,
            self.image,
            &destination,
            false,
            None,
        );
    }

    unsafe fn paint_plain(self, destination: Rect) {
        let bitmap = self.bitmaps.get_or_create(self.url, self.image, self.dc);
        if bitmap.is_null() {
            return;
        }
        let opaque = self.bitmaps.is_opaque(self.url);
        let _timing = self.start_timing(destination, opaque);
        if opaque {
            paint_alpha_image(
                self.dc,
                self.source_dc,
                bitmap,
                self.image,
                &destination,
                true,
                None,
            );
        } else {
            self.paint_translucent(bitmap, destination);
        }
    }

    unsafe fn paint_translucent(self, bitmap: Hbitmap, destination: Rect) {
        let Self {
            dc,
            source_dc,
            url,
            image,
            bitmaps,
        } = self;
        if reflected::paint(dc, source_dc, bitmap, url, image, destination, bitmaps) {
            return;
        }
        let device_sampling = super::affine::ScaledDestination::new(dc, destination);
        let destination = device_sampling
            .as_ref()
            .map_or(destination, |plan| plan.rect());
        let coverage = bitmaps.sparse_coverage(url, image, &destination);
        let Some(scaled) = bitmaps.scaled_image(url, image, bitmap, &destination, dc) else {
            paint_alpha_image(
                dc,
                source_dc,
                bitmap,
                image,
                &destination,
                false,
                coverage.as_deref(),
            );
            return;
        };
        let sparse = scaled.coverage.as_deref().is_some_and(|coverage| {
            crate::windows_app::paint_primitives::paint_sparse_bitmap_from_dc(
                dc,
                source_dc,
                scaled.handle,
                &destination,
                coverage,
            )
        });
        if !sparse {
            crate::windows_app::paint_primitives::paint_alpha_bitmap_from_dc(
                dc,
                source_dc,
                scaled.handle,
                destination.width() as u32,
                destination.height() as u32,
                &destination,
            );
        }
    }
}
