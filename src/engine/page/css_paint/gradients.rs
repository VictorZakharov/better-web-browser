use super::*;
#[allow(clippy::too_many_arguments)]
pub(super) fn raster(
    clip: RectF,
    tile: RectF,
    gradient: &ResolvedGradient,
    radius: f32,
    repeat_x: bool,
    repeat_y: bool,
    width: u32,
    height: u32,
) -> Option<DecodedImage> {
    let mut pixmap = Pixmap::new(width, height)?;
    let scale = Transform::from_scale(width as f32 / clip.width, height as f32 / clip.height);
    let tile_width = (tile.width * width as f32 / clip.width).ceil().max(1.0) as u32;
    let tile_height = (tile.height * height as f32 / clip.height).ceil().max(1.0) as u32;
    if tile_width > MAX_DECODED_IMAGE_DIMENSION
        || tile_height > MAX_DECODED_IMAGE_DIMENSION
        || (u64::from(tile_width) * u64::from(tile_height) + u64::from(width) * u64::from(height))
            * 4
            > MAX_PAINT_BYTES as u64
    {
        return None;
    }
    let mut source = Pixmap::new(tile_width, tile_height)?;
    let shader = shader(gradient)?;
    let paint = Paint {
        shader,
        ..Paint::default()
    };
    source.fill_rect(
        skia::Rect::from_xywh(0.0, 0.0, tile.width, tile.height)?,
        &paint,
        Transform::from_scale(
            tile_width as f32 / tile.width,
            tile_height as f32 / tile.height,
        ),
        None,
    );
    let mut paint = Paint {
        shader: skia::Pattern::new(
            source.as_ref(),
            SpreadMode::Repeat,
            skia::FilterQuality::Bilinear,
            1.0,
            Transform::from_row(
                tile.width / tile_width as f32,
                0.0,
                0.0,
                tile.height / tile_height as f32,
                tile.x - clip.x,
                tile.y - clip.y,
            ),
        ),
        ..Paint::default()
    };
    paint.anti_alias = true;
    let mut mask = skia::Mask::new(width, height)?;
    mask.fill_path(
        &rounded_rect(clip.width, clip.height, radius)?,
        skia::FillRule::Winding,
        true,
        scale,
    );
    let x = if repeat_x {
        0.0
    } else {
        (tile.x - clip.x).max(0.0)
    };
    let y = if repeat_y {
        0.0
    } else {
        (tile.y - clip.y).max(0.0)
    };
    let right = if repeat_x {
        clip.width
    } else {
        (tile.right() - clip.x).min(clip.width)
    };
    let bottom = if repeat_y {
        clip.height
    } else {
        (tile.bottom() - clip.y).min(clip.height)
    };
    if let Some(rect) = skia::Rect::from_xywh(x, y, right - x, bottom - y) {
        pixmap.fill_rect(rect, &paint, scale, Some(&mask));
    }
    let mut bgra = pixmap.take();
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Some(DecodedImage {
        width,
        height,
        bgra: bgra.into(),
    })
}

fn shader(gradient: &ResolvedGradient) -> Option<skia::Shader<'static>> {
    let stops = gradient
        .stops
        .iter()
        .map(|(offset, color)| {
            GradientStop::new(
                *offset,
                skia::Color::from_rgba8(color.red, color.green, color.blue, color.alpha),
            )
        })
        .collect();
    let spread = if gradient.repeating {
        SpreadMode::Repeat
    } else {
        SpreadMode::Pad
    };
    match gradient.geometry {
        Geometry::Solid(color) => Some(skia::Shader::SolidColor(skia::Color::from_rgba8(
            color.red,
            color.green,
            color.blue,
            color.alpha,
        ))),
        Geometry::Linear { start, end } => skia::LinearGradient::new(
            Point::from_xy(start[0], start[1]),
            Point::from_xy(end[0], end[1]),
            stops,
            spread,
            Transform::identity(),
        ),
        Geometry::Radial {
            center,
            radii,
            start_radius,
            end_radius,
        } => {
            if radii[0] <= 0.0 || radii[1] <= 0.0 {
                return None;
            }
            skia::RadialGradient::new(
                Point::from_xy(0.0, 0.0),
                start_radius,
                Point::from_xy(0.0, 0.0),
                end_radius,
                stops,
                spread,
                Transform::from_row(radii[0], 0.0, 0.0, radii[1], center[0], center[1]),
            )
        }
    }
}

/// Shrinks the painted box to the tile on axes that do not repeat, so an ornament in one corner
/// of a large box does not take an image the size of the box. Rounded corners belong to the box.
pub(super) fn crop_to_tile(item: &mut DisplayItem) {
    let DisplayItem::CssGradient {
        clip_rect,
        tile_rect,
        radius,
        repeat_x,
        repeat_y,
        ..
    } = item
    else {
        return;
    };
    if *radius > 0.0 {
        return;
    }
    let crop = |start: f32, end: f32, tile_start: f32, tile_end: f32| {
        let start = start.max(tile_start);
        (start, (end.min(tile_end) - start).max(0.0))
    };
    if !*repeat_x {
        (clip_rect.x, clip_rect.width) = crop(
            clip_rect.x,
            clip_rect.right(),
            tile_rect.x,
            tile_rect.right(),
        );
    }
    if !*repeat_y {
        (clip_rect.y, clip_rect.height) = crop(
            clip_rect.y,
            clip_rect.bottom(),
            tile_rect.y,
            tile_rect.bottom(),
        );
    }
}

/// The smallest image that shows this gradient at 8 bits per channel.
///
/// Both page painters repeat the nearest texel, so an axis along which the gradient does not vary
/// needs one texel, and a smooth axis needs two for each step of its fastest changing channel.
/// Full-page overlays would otherwise cost several MiB each and crowd the document's own pictures
/// out of the shared decoded-image budget. Rounded corners, tiling and hard stops keep device
/// resolution.
pub(super) fn sufficient_size(item: &DisplayItem, width: u32, height: u32) -> (u32, u32) {
    let DisplayItem::CssGradient {
        clip_rect,
        tile_rect,
        gradient,
        radius,
        ..
    } = item
    else {
        return (width, height);
    };
    let one_tile = (clip_rect.x - tile_rect.x).abs() < 0.01
        && (clip_rect.y - tile_rect.y).abs() < 0.01
        && (clip_rect.width - tile_rect.width).abs() < 0.01
        && (clip_rect.height - tile_rect.height).abs() < 0.01;
    if *radius > 0.0 || !one_tile {
        return (width, height);
    }
    let [across, down] = offsets_crossed(gradient, clip_rect.width, clip_rect.height);
    let steps_per_offset = steepest_stop(gradient);
    let texels = |crossed: f32, limit: u32| {
        if crossed < 1e-4 {
            return 1;
        }
        // A hard stop is infinitely steep, and the cast saturates.
        ((crossed * steps_per_offset * 2.0).ceil() as u32).clamp(1, limit)
    };
    (texels(across, width), texels(down, height))
}

/// Upper bound of the gradient offset covered by the box along each axis.
fn offsets_crossed(gradient: &ResolvedGradient, width: f32, height: f32) -> [f32; 2] {
    match gradient.geometry {
        Geometry::Solid(_) => [0.0; 2],
        Geometry::Linear { start, end } => {
            let line = [end[0] - start[0], end[1] - start[1]];
            let length_squared = line[0] * line[0] + line[1] * line[1];
            [
                width * line[0].abs() / length_squared,
                height * line[1].abs() / length_squared,
            ]
        }
        Geometry::Radial {
            radii,
            start_radius,
            end_radius,
            ..
        } => {
            let span = (end_radius - start_radius).abs();
            [width / (radii[0] * span), height / (radii[1] * span)]
        }
    }
}

/// Eight-bit steps per unit of offset in the fastest changing premultiplied channel.
fn steepest_stop(gradient: &ResolvedGradient) -> f32 {
    if gradient.repeating {
        return f32::INFINITY;
    }
    gradient
        .stops
        .windows(2)
        .map(|pair| {
            let [(from, first), (to, second)] = [pair[0], pair[1]];
            let alpha = f32::from(first.alpha.abs_diff(second.alpha));
            let opacity = f32::from(first.alpha.max(second.alpha)) / 255.0;
            let color = [
                first.red.abs_diff(second.red),
                first.green.abs_diff(second.green),
                first.blue.abs_diff(second.blue),
            ]
            .into_iter()
            .max()
            .map_or(0.0, f32::from);
            let steps = alpha + color * opacity;
            if steps == 0.0 {
                0.0
            } else {
                steps / (to - from).max(0.0)
            }
        })
        .fold(0.0, f32::max)
}
