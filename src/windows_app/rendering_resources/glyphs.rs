//! Cached text-run surfaces assembled from renderer-owned glyph rasters.

use super::super::paint_primitives::bitmap_info;
use super::super::*;
use better_web_browser::engine::{PositionedGlyph, RectF};
use better_web_browser::renderer_protocol::PresentedGlyphRaster;
use std::collections::VecDeque;

const MAX_RUN_DIMENSION: u32 = 8_192;
const MAX_RUN_PIXELS: u64 = 4 * 1024 * 1024;
const MAX_CACHED_RUN_BYTES: usize = 24 * 1024 * 1024;
const MAX_CACHED_RUNS: usize = 4_096;

#[derive(Clone, Copy)]
pub(in crate::windows_app) struct GlyphRunBitmap {
    pub(in crate::windows_app) bitmap: Hbitmap,
    offset_x: i32,
    offset_y: i32,
    pub(in crate::windows_app) source_width: u32,
    pub(in crate::windows_app) source_height: u32,
}

#[derive(Default)]
pub(in crate::windows_app) struct GlyphBitmaps {
    glyphs: HashMap<(u32, Option<[u8; 4]>), Hbitmap>,
    runs: HashMap<(u64, [u8; 4], u32), CachedGlyphRun>,
    run_order: VecDeque<(u64, [u8; 4], u32)>,
    run_bytes: usize,
}

struct CachedGlyphRun {
    bitmap: GlyphRunBitmap,
    bytes: usize,
    glyphs: Vec<PositionedGlyph>,
}

impl GlyphRunBitmap {
    pub(in crate::windows_app) fn destination_rect(
        self,
        text_rect: RectF,
        scroll_y: i32,
        content_top: i32,
        scale: f32,
    ) -> Rect {
        // Renderer rasters are already produced at the final physical DPI. Keep the run at its
        // exact source dimensions; converting its bounds back through CSS floats can ceil one edge
        // at fractional DPI and stretch a one-pixel stem across the entire run.
        let left = ((text_rect.x * scale).round() as i32).saturating_add(self.offset_x);
        let top = content_top
            .saturating_add((text_rect.y * scale).round() as i32)
            .saturating_sub(scroll_y)
            .saturating_add(self.offset_y);
        Rect {
            left,
            top,
            right: left.saturating_add(self.source_width as i32),
            bottom: top.saturating_add(self.source_height as i32),
        }
    }
}

impl GlyphBitmaps {
    pub(in crate::windows_app) unsafe fn get_or_create_run(
        &mut self,
        run_id: u64,
        glyphs: &[PositionedGlyph],
        resources: &HashMap<u32, PresentedGlyphRaster>,
        tint: [u8; 4],
        scale: f32,
        dc: Hdc,
    ) -> Option<GlyphRunBitmap> {
        if run_id == 0 || glyphs.is_empty() || !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        let key = (run_id, tint, scale.to_bits());
        if let Some(run) = self.runs.get(&key)
            && run.glyphs == glyphs
        {
            return Some(run.bitmap);
        }
        self.discard_stale_run(&key);
        let bounds = pixel_bounds(glyphs, resources, scale)?;
        let size = RunSize::measure(bounds, glyphs.len())?;
        self.make_room(size.byte_count)?;
        let image = DecodedImage {
            width: size.width,
            height: size.height,
            bgra: compose_run(glyphs, resources, tint, scale, bounds, size)?.into(),
        };
        let bitmap = create_bitmap(dc, &image, &image.bgra)?;
        let run = GlyphRunBitmap {
            bitmap,
            offset_x: bounds.left,
            offset_y: bounds.top,
            source_width: size.width,
            source_height: size.height,
        };
        self.run_bytes += size.byte_count;
        self.run_order.push_back(key);
        self.runs.insert(
            key,
            CachedGlyphRun {
                bitmap: run,
                bytes: size.byte_count,
                glyphs: glyphs.to_vec(),
            },
        );
        Some(run)
    }

    /// Run IDs are renderer-provided optimization hints, not browser authority. If a
    /// compromised renderer reuses one for different placements, discard the stale surface.
    unsafe fn discard_stale_run(&mut self, key: &(u64, [u8; 4], u32)) {
        if let Some(stale) = self.runs.remove(key) {
            self.run_order.retain(|candidate| candidate != key);
            self.run_bytes = self.run_bytes.saturating_sub(stale.bytes);
            DeleteObject(stale.bitmap.bitmap);
        }
    }

    /// Drops the oldest runs until another one fits the cache.
    unsafe fn make_room(&mut self, byte_count: usize) -> Option<()> {
        while self.run_bytes.saturating_add(byte_count) > MAX_CACHED_RUN_BYTES
            || self.runs.len() >= MAX_CACHED_RUNS
        {
            let oldest = self.run_order.pop_front()?;
            if let Some(expired) = self.runs.remove(&oldest) {
                self.run_bytes = self.run_bytes.saturating_sub(expired.bytes);
                DeleteObject(expired.bitmap.bitmap);
            }
        }
        Some(())
    }

    pub(in crate::windows_app) unsafe fn get_or_create(
        &mut self,
        id: u32,
        image: &DecodedImage,
        tint: Option<[u8; 4]>,
        dc: Hdc,
    ) -> Hbitmap {
        let key = (id, tint);
        if let Some(bitmap) = self.glyphs.get(&key) {
            return *bitmap;
        }
        let tinted;
        let pixels = if let Some(tint) = tint {
            tinted = tint_mask(image, tint);
            tinted.as_slice()
        } else {
            image.bgra.as_ref()
        };
        let Some(bitmap) = create_bitmap(dc, image, pixels) else {
            return null_mut();
        };
        self.glyphs.insert(key, bitmap);
        bitmap
    }

    pub(in crate::windows_app) unsafe fn clear(&mut self) {
        for bitmap in self
            .glyphs
            .drain()
            .map(|(_, bitmap)| bitmap)
            .chain(self.runs.drain().map(|(_, run)| run.bitmap.bitmap))
        {
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
        }
        self.run_order.clear();
        self.run_bytes = 0;
    }
}

impl Drop for GlyphBitmaps {
    fn drop(&mut self) {
        unsafe { self.clear() }
    }
}

#[derive(Clone, Copy)]
struct PixelBounds {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

/// Copies BGRA pixels into a new bitmap of the image's size.
unsafe fn create_bitmap(dc: Hdc, image: &DecodedImage, pixels: &[u8]) -> Option<Hbitmap> {
    let info = bitmap_info(image);
    let mut destination = null_mut();
    let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut destination, null_mut(), 0);
    if bitmap.is_null() || destination.is_null() {
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        return None;
    }
    std::ptr::copy_nonoverlapping(pixels.as_ptr(), destination.cast(), pixels.len());
    Some(bitmap)
}

#[derive(Clone, Copy)]
struct RunSize {
    width: u32,
    height: u32,
    bitmap_bytes: usize,
    /// What the run costs in the cache.
    byte_count: usize,
}

impl RunSize {
    /// Returns nothing for a run that is empty or beyond the surface limits.
    fn measure(bounds: PixelBounds, glyphs: usize) -> Option<Self> {
        let (width, height) = bounds.size()?;
        let pixels = u64::from(width).checked_mul(u64::from(height))?;
        if width == 0
            || height == 0
            || width > MAX_RUN_DIMENSION
            || height > MAX_RUN_DIMENSION
            || pixels > MAX_RUN_PIXELS
        {
            return None;
        }
        let bitmap_bytes = usize::try_from(pixels.checked_mul(4)?).ok()?;
        let byte_count = bitmap_bytes
            .checked_add(glyphs.checked_mul(std::mem::size_of::<PositionedGlyph>())?)?;
        (byte_count <= MAX_CACHED_RUN_BYTES).then_some(Self {
            width,
            height,
            bitmap_bytes,
            byte_count,
        })
    }
}

fn compose_run(
    glyphs: &[PositionedGlyph],
    resources: &HashMap<u32, PresentedGlyphRaster>,
    tint: [u8; 4],
    scale: f32,
    bounds: PixelBounds,
    size: RunSize,
) -> Option<Vec<u8>> {
    let mut bgra = vec![0_u8; size.bitmap_bytes];
    let tint_table = mask_tint_table(tint);
    for glyph in glyphs {
        let resource = glyph_resource(glyph, resources)?;
        let left = scaled_coordinate(glyph.x, scale)?.checked_sub(bounds.left)?;
        let top = scaled_coordinate(glyph.y, scale)?.checked_sub(bounds.top)?;
        let placement =
            GlyphPlacement::new((left, top), &resource.image, (size.width, size.height))?;
        composite_glyph(&mut bgra, placement, resource, &tint_table)?;
    }
    Some(bgra)
}

impl PixelBounds {
    fn size(self) -> Option<(u32, u32)> {
        let width = u32::try_from(self.right.checked_sub(self.left)?).ok()?;
        let height = u32::try_from(self.bottom.checked_sub(self.top)?).ok()?;
        Some((width, height))
    }

    fn of_glyph(
        glyph: &PositionedGlyph,
        resources: &HashMap<u32, PresentedGlyphRaster>,
        scale: f32,
    ) -> Option<Self> {
        let resource = glyph_resource(glyph, resources)?;
        let left = scaled_coordinate(glyph.x, scale)?;
        let top = scaled_coordinate(glyph.y, scale)?;
        Some(Self {
            left,
            top,
            right: left.checked_add(i32::try_from(resource.image.width).ok()?)?,
            bottom: top.checked_add(i32::try_from(resource.image.height).ok()?)?,
        })
    }
}

fn pixel_bounds(
    glyphs: &[PositionedGlyph],
    resources: &HashMap<u32, PresentedGlyphRaster>,
    scale: f32,
) -> Option<PixelBounds> {
    let mut bounds = PixelBounds::of_glyph(glyphs.first()?, resources, scale)?;
    for glyph in &glyphs[1..] {
        let next = PixelBounds::of_glyph(glyph, resources, scale)?;
        bounds.left = bounds.left.min(next.left);
        bounds.top = bounds.top.min(next.top);
        bounds.right = bounds.right.max(next.right);
        bounds.bottom = bounds.bottom.max(next.bottom);
    }
    Some(bounds)
}

fn glyph_resource<'a>(
    glyph: &PositionedGlyph,
    resources: &'a HashMap<u32, PresentedGlyphRaster>,
) -> Option<&'a PresentedGlyphRaster> {
    let resource = resources.get(&glyph.raster_id)?;
    (resource.color == glyph.color).then_some(resource)
}

fn scaled_coordinate(value: f32, scale: f32) -> Option<i32> {
    let value = value * scale;
    (value.is_finite() && value >= i32::MIN as f32 && value <= i32::MAX as f32)
        .then_some(value.round() as i32)
}

/// Where one raster lies in its run's pixels.
#[derive(Clone, Copy)]
struct GlyphPlacement {
    left: usize,
    top: usize,
    source_width: usize,
    source_height: usize,
    destination_width: usize,
}

impl GlyphPlacement {
    fn new(
        (left, top): (i32, i32),
        source: &DecodedImage,
        (destination_width, destination_height): (u32, u32),
    ) -> Option<Self> {
        let placement = Self {
            left: usize::try_from(left).ok()?,
            top: usize::try_from(top).ok()?,
            source_width: usize::try_from(source.width).ok()?,
            source_height: usize::try_from(source.height).ok()?,
            destination_width: usize::try_from(destination_width).ok()?,
        };
        let right = placement.left.checked_add(placement.source_width)?;
        let bottom = placement.top.checked_add(placement.source_height)?;
        (right <= placement.destination_width
            && bottom <= usize::try_from(destination_height).ok()?)
        .then_some(placement)
    }

    /// The byte ranges of one raster row in the raster and in the run.
    fn row(self, source_y: usize) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>)> {
        let row_bytes = self.source_width.checked_mul(4)?;
        let source_start = source_y.checked_mul(row_bytes)?;
        let destination_start = self
            .top
            .checked_add(source_y)?
            .checked_mul(self.destination_width)?
            .checked_add(self.left)?
            .checked_mul(4)?;
        Some((
            source_start..source_start.checked_add(row_bytes)?,
            destination_start..destination_start.checked_add(row_bytes)?,
        ))
    }
}

fn composite_glyph(
    destination: &mut [u8],
    placement: GlyphPlacement,
    resource: &PresentedGlyphRaster,
    tint_table: &[[u8; 4]; 256],
) -> Option<()> {
    for source_y in 0..placement.source_height {
        let (source, target) = placement.row(source_y)?;
        let source_row = resource.image.bgra.get(source)?;
        let destination_row = destination.get_mut(target)?;
        for (source, destination) in source_row
            .chunks_exact(4)
            .zip(destination_row.chunks_exact_mut(4))
        {
            let pixel = if resource.color {
                [source[0], source[1], source[2], source[3]]
            } else {
                tint_table[usize::from(source[3])]
            };
            if destination[3] == 0 {
                destination.copy_from_slice(&pixel);
            } else if pixel[3] != 0 {
                source_over(destination, pixel);
            }
        }
    }
    Some(())
}

fn tint_pixel(mask_alpha: u8, tint: [u8; 4]) -> [u8; 4] {
    let alpha = u16::from(mask_alpha) * u16::from(tint[3]) / 255;
    [
        (u16::from(tint[2]) * alpha / 255) as u8,
        (u16::from(tint[1]) * alpha / 255) as u8,
        (u16::from(tint[0]) * alpha / 255) as u8,
        alpha as u8,
    ]
}

fn mask_tint_table(tint: [u8; 4]) -> [[u8; 4]; 256] {
    std::array::from_fn(|alpha| tint_pixel(alpha as u8, tint))
}

fn source_over(destination: &mut [u8], source: [u8; 4]) {
    let inverse_alpha = 255_u16 - u16::from(source[3]);
    for channel in 0..3 {
        destination[channel] = u16::from(source[channel])
            .saturating_add(u16::from(destination[channel]) * inverse_alpha / 255)
            .min(255) as u8;
    }
    destination[3] = u16::from(source[3])
        .saturating_add(u16::from(destination[3]) * inverse_alpha / 255)
        .min(255) as u8;
}

fn tint_mask(image: &DecodedImage, tint: [u8; 4]) -> Vec<u8> {
    let mut tinted = Vec::with_capacity(image.bgra.len());
    let table = mask_tint_table(tint);
    for pixel in image.bgra.chunks_exact(4) {
        tinted.extend_from_slice(&table[usize::from(pixel[3])]);
    }
    tinted
}

#[cfg(test)]
mod tests;
