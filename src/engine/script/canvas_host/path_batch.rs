//! Solid source-over paths and rectangles painted together inside the canvas bitmap.
//!
//! The general painter takes one JSON request plus copies of the affected pixels
//! and returns new pixels. A texture made of thousands of short strokes spends
//! more on that than on painting. Here many paths arrive in two number arrays,
//! their coverage is computed on several threads, and they are then painted in
//! order, touching covered pixels only. Geometry, coverage and compositing are
//! the functions the general painter uses, so the pixels are the same.
//!
//! Requests come from `canvas_path_batch.js`, which keeps every path the native
//! stroker could decline away from here.

use super::bands;
use super::coverage::Region;
use super::coverage_storage::Coverage;
use super::mask_cache::{self, Kind};
use super::path::Part;
use super::pool;
use super::raster_clip::Clip;
use super::solid_mask::{Paint, byte};
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

/// Numbers of one path, in the order the script writes them.
pub(in crate::engine::script) const NUMBERS: usize = 22;
pub(in crate::engine::script) const MAX_PATHS: usize = 256;
pub(in crate::engine::script) const MAX_GEOMETRY: usize = 32768;
/// Waking a thread costs more than a few small shapes cost to rasterize.
const PATHS_PER_THREAD: usize = 4;
/// A long batch is a texture being drawn once, so its shapes are not looked up
/// or kept; an animated drawing repeats a few and finds them in the cache.
const MAX_CACHED_BATCH: usize = 64;

pub(super) struct Pen {
    pub line_width: f32,
    pub miter_limit: f32,
    pub cap: &'static str,
    pub join: &'static str,
    pub transform: [f32; 6],
}

struct Item<'a> {
    numbers: &'a [f64; NUMBERS],
    geometry: &'a [f64],
    place: [usize; 4],
    color: [f64; 4],
    opacity: f64,
    clip: Option<Clip<'a>>,
    shape: Shape,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Path(Kind),
    /// Every pixel of the region, painted source-over.
    Full,
    /// Every pixel of the region takes the colour's bytes.
    Replace,
    /// A rectangle with sides along the axes that may lie inside pixels.
    Aligned,
}

/// The painted area, which stands for the work of a batch.
pub(in crate::engine::script) fn pixels(numbers: &[f64]) -> usize {
    let (entries, _) = numbers.as_chunks::<NUMBERS>();
    entries
        .iter()
        .map(|entry| (entry[2] * entry[3]) as usize)
        .sum()
}

/// Returns `None`, with no pixel changed, for a malformed batch.
pub(in crate::engine::script) fn paint(
    bitmap: &mut [u8],
    numbers: &[f64],
    geometry: &[f64],
    clips: &[&[u8]],
    [bitmap_width, bitmap_height]: [usize; 2],
) -> Option<()> {
    let pixels = bitmap_width.checked_mul(bitmap_height)?;
    if pixels == 0
        || pixels > MAX_CANVAS_PIXELS
        || bitmap.len() != pixels * 4
        || numbers.len() > MAX_PATHS * NUMBERS
        || geometry.len() > MAX_GEOMETRY
    {
        return None;
    }
    let (entries, rest) = numbers.as_chunks::<NUMBERS>();
    if !rest.is_empty() {
        return None;
    }
    let mut remaining = geometry;
    let mut items = Vec::with_capacity(entries.len());
    for entry in entries {
        let item = Item::new(entry, &mut remaining, clips, [bitmap_width, bitmap_height])?;
        items.push(item);
    }
    let masks = coverages(&items);
    for (item, mask) in items.iter().zip(&masks) {
        let [left, top, width, height] = item.place;
        if !matches!(item.shape, Shape::Path(_)) {
            let rows = bitmap
                .chunks_exact_mut(bitmap_width * 4)
                .skip(top)
                .take(height)
                .map(|pixels| &mut pixels[left * 4..][..width * 4]);
            if item.shape == Shape::Aligned {
                super::rectangle::paint_aligned(
                    rows,
                    [left, top, width],
                    item.edges(),
                    item.color,
                    item.opacity,
                    item.clip.as_ref(),
                );
                continue;
            }
            for (row, pixels) in rows.enumerate() {
                item.fill(row * width, pixels);
            }
            continue;
        }
        // The script admits only paths with coverage; an unexpected refusal
        // paints nothing rather than failing the paths around it.
        let Some(mask) = mask else { continue };
        super::solid_mask::composite_coverage_in_bitmap(
            mask,
            bitmap,
            [bitmap_width, left, top, width],
            item.color,
            item.opacity,
            item.clip.as_ref(),
        )?;
    }
    Some(())
}

impl<'a> Item<'a> {
    fn new(
        numbers: &'a [f64; NUMBERS],
        geometry: &mut &'a [f64],
        clips: &[&'a [u8]],
        [bitmap_width, bitmap_height]: [usize; 2],
    ) -> Option<Self> {
        let place = integers(numbers[..4].try_into().ok()?)?;
        let [left, top, width, height] = place;
        if width == 0 || height == 0 || left + width > bitmap_width || top + height > bitmap_height
        {
            return None;
        }
        let color: [f64; 4] = numbers[4..8].try_into().ok()?;
        let opacity = numbers[8];
        if color.iter().any(|value| !(0.0..=255.0).contains(value))
            || !(0.0..=1.0).contains(&opacity)
        {
            return None;
        }
        let [clip, length] = integers([numbers[9], numbers[10]])?;
        let clip = match clip.checked_sub(1) {
            Some(index) => Some(Clip::from_bitmap(
                clips.get(index)?,
                [bitmap_width, bitmap_height],
                place,
            )?),
            None => None,
        };
        let (own, rest) = geometry.split_at_checked(length)?;
        *geometry = rest;
        let shape = match numbers[11] {
            0.0 | 1.0 => Shape::Path(Kind::Fill),
            2.0 => {
                pen(numbers)?;
                Shape::Path(Kind::Stroke)
            }
            3.0 => Shape::Full,
            4.0 => Shape::Replace,
            5.0 if numbers[12..16].iter().all(|edge| edge.is_finite()) => Shape::Aligned,
            _ => return None,
        };
        Some(Self {
            numbers,
            geometry: own,
            place,
            color,
            opacity,
            clip,
            shape,
        })
    }

    /// The left, top, right and bottom of an aligned rectangle.
    fn edges(&self) -> [f64; 4] {
        std::array::from_fn(|index| self.numbers[12 + index])
    }

    /// Paints one row of a rectangle, whose first pixel is `start` in its region.
    fn fill(&self, start: usize, row: &mut [u8]) {
        let paint = Paint::shared(self.color, self.opacity, false);
        let bytes = self.color.map(byte);
        for (index, pixel) in row.chunks_exact_mut(4).enumerate() {
            if self
                .clip
                .as_ref()
                .is_some_and(|clip| !clip.allows(start + index))
            {
                continue;
            }
            if self.shape == Shape::Replace {
                pixel.copy_from_slice(&bytes);
            } else {
                paint.apply(pixel, 255);
            }
        }
    }

    fn rasterize(&self) -> Option<Vec<u8>> {
        let [left, top, width, height] = self.place;
        let region = Region {
            width: width as u32,
            height: height as u32,
            left: left as i32,
            top: top as i32,
        };
        let parts = parts(self.geometry)?;
        match self.shape {
            Shape::Path(Kind::Fill) => {
                super::fill::rasterize_fill(region, self.numbers[11] == 1.0, parts)
            }
            Shape::Path(Kind::Stroke) => {
                super::path::rasterize_stroke(region, pen(self.numbers)?, parts)
            }
            Shape::Full | Shape::Replace | Shape::Aligned => None,
        }
    }

    /// Everything that decides coverage, and no paint.
    fn key(&self) -> Vec<u8> {
        self.numbers[..4]
            .iter()
            .chain(&self.numbers[11..])
            .chain(self.geometry)
            .flat_map(|value| value.to_bits().to_le_bytes())
            .collect()
    }
}

fn coverages(items: &[Item<'_>]) -> Vec<Option<Arc<Coverage>>> {
    let paths = (0..items.len())
        .filter_map(|index| match items[index].shape {
            Shape::Path(kind) => Some((index, kind)),
            Shape::Full | Shape::Replace | Shape::Aligned => None,
        })
        .collect::<Vec<_>>();
    let mut masks = vec![None; items.len()];
    let cached = paths.len() <= MAX_CACHED_BATCH;
    let mut missing = Vec::with_capacity(paths.len());
    for (index, kind) in paths {
        let key = if cached {
            items[index].key()
        } else {
            Vec::new()
        };
        if cached {
            masks[index] = mask_cache::find_packed(kind, "batch", &key);
        }
        if masks[index].is_none() {
            missing.push((index, kind, key));
        }
    }
    // A few shapes are worth several threads when they are large.
    let pixels = missing
        .iter()
        .map(|(index, ..)| items[*index].place[2] * items[*index].place[3])
        .sum();
    let many = (missing.len() / PATHS_PER_THREAD).min(pool::available_threads());
    let threads = bands::threads_for(pixels).max(many).min(missing.len());
    let wanted = missing
        .iter()
        .map(|(index, ..)| &items[*index])
        .collect::<Vec<_>>();
    for ((index, kind, key), mask) in missing.into_iter().zip(rasterize(&wanted, threads)) {
        if cached && let Some(mask) = &mask {
            mask_cache::keep_packed(kind, "batch", &key, mask);
        }
        masks[index] = mask;
    }
    masks
}

fn rasterize(items: &[&Item<'_>], threads: usize) -> Vec<Option<Arc<Coverage>>> {
    let coverage = |item: &Item<'_>| item.rasterize().map(|mask| Arc::new(Coverage::new(mask)));
    if threads < 2 {
        return items.iter().map(|item| coverage(item)).collect();
    }
    let next = AtomicUsize::new(0);
    let masks = items.iter().map(|_| OnceLock::new()).collect::<Vec<_>>();
    pool::run(threads, &|| {
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(index) else { return };
            let _ = masks[index].set(coverage(item));
        }
    });
    // A thread that failed left its path undone.
    std::iter::zip(items, masks)
        .map(|(item, mask)| mask.into_inner().unwrap_or_else(|| coverage(item)))
        .collect()
}

fn parts(geometry: &[f64]) -> Option<Vec<Part>> {
    let mut parts = Vec::new();
    let mut remaining = geometry;
    while let [points, closed, rest @ ..] = remaining {
        let [points, closed] = integers([*points, *closed])?;
        let (coordinates, rest) = rest.split_at_checked(points.checked_mul(2)?)?;
        parts.push(Part {
            points: coordinates
                .chunks_exact(2)
                .map(|point| [point[0] as f32, point[1] as f32])
                .collect(),
            closed: closed == 1,
        });
        remaining = rest;
    }
    remaining.is_empty().then_some(parts)
}

fn integers<const N: usize>(values: [f64; N]) -> Option<[usize; N]> {
    values
        .iter()
        .all(|value| (0.0..=MAX_GEOMETRY as f64).contains(value) && value.fract() == 0.0)
        .then(|| values.map(|value| value as usize))
}

fn pen(numbers: &[f64; NUMBERS]) -> Option<Pen> {
    Some(Pen {
        line_width: numbers[12] as f32,
        miter_limit: numbers[13] as f32,
        cap: match numbers[14] {
            0.0 => "butt",
            1.0 => "round",
            2.0 => "square",
            _ => return None,
        },
        join: match numbers[15] {
            0.0 => "miter",
            1.0 => "round",
            2.0 => "bevel",
            _ => return None,
        },
        transform: std::array::from_fn(|index| numbers[16 + index] as f32),
    })
}

#[cfg(test)]
mod tests;
