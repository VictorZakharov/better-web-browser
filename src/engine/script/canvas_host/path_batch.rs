//! Solid source-over paths painted together inside the canvas bitmap.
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
use super::raster_clip::Clip;
use super::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Numbers of one path, in the order the script writes them.
pub(in crate::engine::script) const NUMBERS: usize = 22;
pub(in crate::engine::script) const MAX_PATHS: usize = 256;
pub(in crate::engine::script) const MAX_GEOMETRY: usize = 32768;
/// Threads cost more to start than a few small shapes cost to rasterize.
const PATHS_PER_THREAD: usize = 16;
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
    kind: Kind,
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
        // The script admits only paths with coverage; an unexpected refusal
        // paints nothing rather than failing the paths around it.
        let Some(mask) = mask else { continue };
        let [left, top, width, _] = item.place;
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
        let kind = match numbers[11] {
            0.0 | 1.0 => Kind::Fill,
            2.0 => {
                pen(numbers)?;
                Kind::Stroke
            }
            _ => return None,
        };
        Some(Self {
            numbers,
            geometry: own,
            place,
            color,
            opacity,
            clip,
            kind,
        })
    }

    fn rasterize(&self) -> Option<Vec<u8>> {
        let [left, top, width, height] = self.place;
        let region = Region {
            width: width as u32,
            height: height as u32,
            left: left as i32,
            top: top as i32,
            antialias: true,
        };
        let parts = parts(self.geometry)?;
        match self.kind {
            Kind::Fill => super::fill::rasterize_fill(region, self.numbers[11] == 1.0, parts),
            Kind::Stroke => super::path::rasterize_stroke(region, pen(self.numbers)?, parts),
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
    if items.len() > MAX_CACHED_BATCH {
        let threads = (items.len() / PATHS_PER_THREAD).min(bands::available_threads());
        return rasterize(&items.iter().collect::<Vec<_>>(), threads);
    }
    let keys = items.iter().map(Item::key).collect::<Vec<_>>();
    let mut masks = std::iter::zip(items, &keys)
        .map(|(item, key)| mask_cache::find_packed(item.kind, "batch", key))
        .collect::<Vec<_>>();
    let missing = (0..items.len())
        .filter(|&index| masks[index].is_none())
        .collect::<Vec<_>>();
    // A few shapes are worth several threads when they are large.
    let pixels = missing
        .iter()
        .map(|&index| items[index].place[2] * items[index].place[3])
        .sum();
    let threads = bands::threads_for(pixels).min(missing.len());
    let wanted = missing
        .iter()
        .map(|&index| &items[index])
        .collect::<Vec<_>>();
    for (index, mask) in missing.into_iter().zip(rasterize(&wanted, threads)) {
        if let Some(mask) = &mask {
            mask_cache::keep_packed(items[index].kind, "batch", &keys[index], mask);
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
    let run = || {
        let mut done = Vec::new();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(index) else {
                return done;
            };
            done.push((index, coverage(item)));
        }
    };
    let mut masks = vec![None; items.len()];
    std::thread::scope(|scope| {
        // The calling thread works too. If another thread cannot start or fails,
        // the paths it did not finish are done below.
        let helpers: Vec<_> = (1..threads)
            .map_while(|_| {
                std::thread::Builder::new()
                    .name("breeze-canvas-raster".into())
                    .spawn_scoped(scope, run)
                    .ok()
            })
            .collect();
        for (index, mask) in run().into_iter().chain(
            helpers
                .into_iter()
                .filter_map(|helper| helper.join().ok())
                .flatten(),
        ) {
            masks[index] = mask;
        }
    });
    masks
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
