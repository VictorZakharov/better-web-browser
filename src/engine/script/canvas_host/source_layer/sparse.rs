//! Sparse shadow storage is an allocation strategy, not a different operator.
//! An omitted source pixel is transparent, including for destructive modes.

use super::{Operator, shadow::Layer};

pub(super) fn composite(
    destination: &mut [u8],
    width: u32,
    height: u32,
    layer: &Layer,
    operator: Operator,
    clip: Option<&[u8]>,
    opaque: bool,
) -> Option<()> {
    let size = [width, height];
    composite_in(destination, size, layer, operator, clip, opaque, true)
}

/// `composite` that leaves pixels outside the layer alone unless `everywhere` is set.
pub(super) fn composite_in(
    destination: &mut [u8],
    [width, height]: [u32; 2],
    layer: &Layer,
    operator: Operator,
    clip: Option<&[u8]>,
    opaque: bool,
    everywhere: bool,
) -> Option<()> {
    if !fits(destination, [width, height], layer, clip)?
        || opaque && destination.chunks_exact(4).any(|pixel| pixel[3] != 255)
    {
        return None;
    }
    let paint = Paint {
        operator,
        clip,
        opaque,
        preserves: operator.transparent_preserves_backdrop(),
    };
    // Normalize hidden RGB exactly as the dense compositor does. For operators
    // that erase transparent-source areas, apply the omitted zero pixels too.
    if everywhere && (!paint.preserves || !opaque) {
        paint.outside(destination, [width as usize, height as usize], layer.bounds);
    }
    paint.layer(destination, width as usize, layer);
    Some(())
}

fn fits(
    destination: &[u8],
    [width, height]: [u32; 2],
    layer: &Layer,
    clip: Option<&[u8]>,
) -> Option<bool> {
    let [left, top, right, bottom] = layer.bounds;
    let pixels = (width as usize).checked_mul(height as usize)?;
    Some(
        width != 0
            && height != 0
            && pixels <= crate::limits::MAX_CANVAS_PIXELS
            && destination.len() == pixels.checked_mul(4)?
            && has_bounds_within(layer, width, height)
            && layer.pixels.len() == (right - left) as usize * (bottom - top) as usize * 4
            && clip.is_none_or(|bits| bits.len() == pixels.div_ceil(8)),
    )
}

fn has_bounds_within(layer: &Layer, width: u32, height: u32) -> bool {
    let [left, top, right, bottom] = layer.bounds;
    left <= right && top <= bottom && right <= width && bottom <= height
}

#[derive(Clone, Copy)]
struct Paint<'a> {
    operator: Operator,
    clip: Option<&'a [u8]>,
    opaque: bool,
    /// Whether transparent source leaves a visible backdrop as it is.
    preserves: bool,
}

impl Paint<'_> {
    #[inline]
    fn allows(&self, index: usize) -> bool {
        self.clip
            .is_none_or(|bits| bits[index / 8] & (1 << (index % 8)) != 0)
    }

    /// Whether transparent source changes a pixel: always for an erasing operator, and
    /// otherwise only to clear hidden RGB.
    #[inline]
    fn changes_under_transparent(&self, pixel: &[u8]) -> bool {
        !self.preserves || pixel[3] == 0 && pixel[..3] != [0, 0, 0]
    }

    /// Paints the transparent source pixels that a layer with these bounds omits.
    fn outside(
        self,
        destination: &mut [u8],
        [width, height]: [usize; 2],
        [left, top, right, bottom]: [u32; 4],
    ) {
        for y in 0..height {
            let outside = if y < top as usize || y >= bottom as usize {
                [0..width, width..width]
            } else {
                [0..left as usize, right as usize..width]
            };
            for range in outside {
                self.transparent(destination, y * width + range.start..y * width + range.end);
            }
        }
    }

    fn transparent(self, destination: &mut [u8], indices: std::ops::Range<usize>) {
        let first = indices.start;
        for (offset, pixel) in destination[first * 4..indices.end * 4]
            .chunks_exact_mut(4)
            .enumerate()
        {
            if self.changes_under_transparent(pixel) && self.allows(first + offset) {
                self.operator
                    .pixel_with_alpha(pixel, [0.0; 4], 1.0, self.opaque);
            }
        }
    }

    fn layer(self, destination: &mut [u8], width: usize, layer: &Layer) {
        let [left, top, right, bottom] = layer.bounds;
        let row_bytes = (right - left) as usize * 4;
        if row_bytes == 0 {
            return;
        }
        let bitmap_row = width * 4;
        let rows = &mut destination[top as usize * bitmap_row..bottom as usize * bitmap_row];
        super::super::bands::paint(rows, bitmap_row, |first, band| {
            for (y, (pixels, row)) in band
                .chunks_exact_mut(bitmap_row)
                .zip(layer.pixels.chunks_exact(row_bytes).skip(first))
                .enumerate()
            {
                let start = (top as usize + first + y) * width + left as usize;
                self.row(&mut pixels[left as usize * 4..][..row_bytes], row, start);
            }
        });
    }

    /// Paints one row of source pixels. `start` is the canvas index of the first one.
    #[inline]
    fn row(self, pixels: &mut [u8], source: &[u8], start: usize) {
        for (column, (pixel, source)) in pixels
            .chunks_exact_mut(4)
            .zip(source.chunks_exact(4))
            .enumerate()
        {
            if !self.allows(start + column)
                || source[3] == 0 && !self.changes_under_transparent(pixel)
            {
                continue;
            }
            self.operator.pixel_with_alpha(
                pixel,
                std::array::from_fn(|i| f64::from(source[i])),
                1.0,
                self.opaque,
            );
        }
    }
}

#[cfg(test)]
mod tests;
