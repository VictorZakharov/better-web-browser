//! Alpha mask composition. RGB values never affect mask work or alpha coverage.
use super::*;
use crate::engine::css::{ClipOutline, MaskComposite};

pub(super) fn key(item: &DisplayItem, images: &HashMap<String, DecodedImage>) -> Option<String> {
    if let DisplayItem::BeginMask { url, .. } = item {
        return Some(url.clone());
    }
    let DisplayItem::BeginCssMask { bounds, layers, .. } = item else {
        return None;
    };
    // Relative geometry lets an unchanged mask keep its pixels wherever the box moves.
    let mut descriptor = [item.clone()];
    crate::engine::layout::translate_display_items(&mut descriptor, -bounds.x, -bounds.y);
    let mut hash = Sha256::new();
    hash.update(format!(
        "{:?}:{descriptor:?}",
        (bounds.width, bounds.height)
    ));
    for layer in layers {
        if let DisplayItem::BackgroundImage { url, .. } = layer {
            // Immutable resource identity changes when same-URL pixels are replaced.
            if let Some(image) = images.get(url) {
                hash.update(format!(
                    "{}:{}:{:p}",
                    image.width,
                    image.height,
                    image.bgra.as_ptr()
                ));
            }
        }
    }
    Some(format!("{PREFIX}mask:{:x}", hash.finalize()))
}

pub(super) fn raster(
    item: &DisplayItem,
    width: u32,
    height: u32,
    images: &HashMap<String, DecodedImage>,
) -> Option<DecodedImage> {
    let DisplayItem::BeginCssMask {
        bounds,
        layers,
        operators,
        outline,
    } = item
    else {
        return None;
    };
    if let Some(outline) = outline {
        return outline_raster(outline, *bounds, width, height);
    }
    if layers.len() > 32 {
        return None;
    }
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    let mut coverage = vec![0u8; width as usize * height as usize];
    for (index, layer) in layers.iter().enumerate() {
        coverage.fill(0);
        layer_coverage(layer, *bounds, [width, height], images, &mut coverage);
        // The bottom layer has nothing below it, so its own operator is ignored.
        let operator = if index == 0 {
            MaskComposite::Add
        } else {
            operators.get(index).copied().unwrap_or_default()
        };
        for (pixel, alpha) in pixels.chunks_exact_mut(4).zip(&coverage) {
            pixel[3] = operator.combine(*alpha, pixel[3]);
        }
    }
    for pixel in pixels.chunks_exact_mut(4) {
        pixel[0] = pixel[3];
        pixel[1] = pixel[3];
        pixel[2] = pixel[3];
    }
    Some(DecodedImage {
        width,
        height,
        bgra: pixels.into(),
    })
}

/// Writes one layer's alpha. Layers whose image is missing or unusable stay transparent.
fn layer_coverage(
    layer: &DisplayItem,
    bounds: RectF,
    [width, height]: [u32; 2],
    images: &HashMap<String, DecodedImage>,
    coverage: &mut [u8],
) {
    let DisplayItem::BackgroundImage {
        clip_rect,
        tile_rect,
        url,
        repeat_x,
        repeat_y,
        ..
    } = layer
    else {
        if let Some(source) = paint_raster(layer, width, height) {
            for (alpha, mask) in coverage.iter_mut().zip(source.bgra.chunks_exact(4)) {
                *alpha = mask[3];
            }
        }
        return;
    };
    let Some(source) = images.get(url) else {
        return;
    };
    // SVG <mask> references are not ordinary SVG images. Leave unsupported
    // references transparent rather than misinterpret them as root SVG pixels.
    let base = url
        .split('#')
        .next()
        .unwrap_or(url)
        .split('?')
        .next()
        .unwrap_or(url);
    if url.contains('#') && (base.ends_with(".svg") || base.starts_with("data:image/svg+xml")) {
        return;
    }
    if !valid_tile(*tile_rect)
        || source.bgra.len() != source.width as usize * source.height as usize * 4
    {
        return;
    }
    let (step_x, step_y) = (bounds.width / width as f32, bounds.height / height as f32);
    for (i, alpha) in coverage.iter_mut().enumerate() {
        let x = bounds.x + ((i % width as usize) as f32 + 0.5) * step_x;
        let y = bounds.y + ((i / width as usize) as f32 + 0.5) * step_y;
        *alpha = sample(source, *clip_rect, *tile_rect, [x, y], *repeat_x, *repeat_y);
    }
}

fn outline_raster(
    outline: &ClipOutline,
    bounds: RectF,
    width: u32,
    height: u32,
) -> Option<DecodedImage> {
    let mut pixmap = Pixmap::new(width, height)?;
    let mut path = PathBuilder::new();
    for (index, [x, y]) in outline.points.iter().enumerate() {
        let x = (x - bounds.x) * width as f32 / bounds.width;
        let y = (y - bounds.y) * height as f32 / bounds.height;
        if index == 0 {
            path.move_to(x, y);
        } else {
            path.line_to(x, y);
        }
    }
    path.close();
    // A polygon without area has no path and clips everything away.
    if let Some(path) = path.finish() {
        let mut paint = Paint::default();
        paint.set_color(skia::Color::WHITE);
        let rule = if outline.even_odd {
            skia::FillRule::EvenOdd
        } else {
            skia::FillRule::Winding
        };
        pixmap.fill_path(&path, &paint, rule, Transform::identity(), None);
    }
    // White is identical in premultiplied RGBA and BGRA.
    Some(DecodedImage {
        width,
        height,
        bgra: pixmap.take().into(),
    })
}

fn valid_tile(tile: RectF) -> bool {
    [tile.x, tile.y, tile.width, tile.height]
        .iter()
        .all(|v| v.is_finite())
        && tile.width > 0.0
        && tile.height > 0.0
}

fn sample(
    source: &DecodedImage,
    clip: RectF,
    tile: RectF,
    point: [f32; 2],
    repeat_x: bool,
    repeat_y: bool,
) -> u8 {
    let [x, y] = point;
    if x < clip.x
        || x >= clip.right()
        || y < clip.y
        || y >= clip.bottom()
        || (!repeat_x && (x < tile.x || x >= tile.right()))
        || (!repeat_y && (y < tile.y || y >= tile.bottom()))
        || source.width == 0
        || source.height == 0
    {
        return 0;
    }
    let x = (x - tile.x).rem_euclid(tile.width) * source.width as f32 / tile.width - 0.5;
    let y = (y - tile.y).rem_euclid(tile.height) * source.height as f32 / tile.height - 0.5;
    let ix = x.floor() as i64;
    let iy = y.floor() as i64;
    let at = |x: i64, y: i64| {
        let axis = |v: i64, max: u32, repeat| {
            if repeat {
                v.rem_euclid(i64::from(max)) as usize
            } else {
                v.clamp(0, i64::from(max) - 1) as usize
            }
        };
        source.bgra[(axis(y, source.height, repeat_y) * source.width as usize
            + axis(x, source.width, repeat_x))
            * 4
            + 3] as f32
    };
    let fx = x - x.floor();
    let fy = y - y.floor();
    ((at(ix, iy) * (1.0 - fx) + at(ix + 1, iy) * fx) * (1.0 - fy)
        + (at(ix, iy + 1) * (1.0 - fx) + at(ix + 1, iy + 1) * fx) * fy)
        .round() as u8
}

#[cfg(test)]
mod tests;
