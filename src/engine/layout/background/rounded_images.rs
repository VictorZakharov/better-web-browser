//! Rounded corners of background and replaced images.
//!
//! Colors, borders and gradients carry their radius to the painters. Bitmaps do not: one that
//! reaches a rounded corner is painted through the corner's antialiased coverage.
//! https://drafts.csswg.org/css-backgrounds-3/#corner-clipping
use super::super::*;
use crate::engine::css::ClipOutline;

#[cfg(test)]
mod tests;

/// The mask group to open before `item`, when `rect`'s corners cut into what it paints.
pub(in crate::engine::layout) fn corner_mask(
    item: &DisplayItem,
    rect: RectF,
    radius: f32,
) -> Option<DisplayItem> {
    let painted = match item {
        DisplayItem::BackgroundImage {
            clip_rect,
            tile_rect,
            repeat_x,
            repeat_y,
            ..
        } => RectF {
            x: if *repeat_x { clip_rect.x } else { tile_rect.x },
            y: if *repeat_y { clip_rect.y } else { tile_rect.y },
            width: if *repeat_x {
                clip_rect.width
            } else {
                tile_rect.width
            },
            height: if *repeat_y {
                clip_rect.height
            } else {
                tile_rect.height
            },
        },
        DisplayItem::Image { rect, .. } => *rect,
        _ => return None,
    };
    if radius <= 0.0 || clears_corners(painted, rect, radius) {
        return None;
    }
    Some(DisplayItem::BeginCssMask {
        bounds: rect,
        layers: Vec::new(),
        operators: Vec::new(),
        outline: Some(outline(rect, radius)),
    })
}

/// Whether every corner of `painted` lies inside the rounded box, as for an icon in a button.
fn clears_corners(painted: RectF, rect: RectF, radius: f32) -> bool {
    let depth = |start: f32, end: f32| (radius - start.min(end)).max(0.0);
    let (left, right) = (painted.x - rect.x, rect.right() - painted.right());
    let (top, bottom) = (painted.y - rect.y, rect.bottom() - painted.bottom());
    [left, right].into_iter().all(|horizontal| {
        [top, bottom].into_iter().all(|vertical| {
            depth(horizontal, radius).hypot(depth(vertical, radius)) <= radius
                && horizontal >= 0.0
                && vertical >= 0.0
        })
    })
}

fn outline(rect: RectF, radius: f32) -> ClipOutline {
    // Eight segments keep a 16px corner within a tenth of a pixel of its arc.
    let segments = (radius / 2.0).ceil().clamp(8.0, 64.0) as usize;
    let mut points = Vec::with_capacity(4 * (segments + 1));
    let (left, right) = (rect.x + radius, rect.right() - radius);
    let (top, bottom) = (rect.y + radius, rect.bottom() - radius);
    for (corner, center) in [[right, bottom], [left, bottom], [left, top], [right, top]]
        .into_iter()
        .enumerate()
    {
        for step in 0..=segments {
            let turns = corner as f32 + step as f32 / segments as f32;
            let (sine, cosine) = (turns * std::f32::consts::FRAC_PI_2).sin_cos();
            points.push([center[0] + radius * cosine, center[1] + radius * sine]);
        }
    }
    ClipOutline {
        even_odd: false,
        points,
    }
}

/// The radius left at a replaced element's content box, inside its border and padding.
/// https://drafts.csswg.org/css-backgrounds-3/#corner-shaping
pub(in crate::engine::layout) fn content_radius(style: &ComputedStyle, content: RectF) -> f32 {
    if matches!(style.border_radius, Length::Px(radius) if radius <= 0.0) {
        return 0.0;
    }
    let border = style.border_width.resolve(content.width, style.font_size);
    let padding = style.padding.resolve(content.width, style.font_size);
    let left = border.left + padding.left;
    let top = border.top + padding.top;
    let outer = RectF {
        x: content.x - left,
        y: content.y - top,
        width: content.width + border.horizontal() + padding.horizontal(),
        height: content.height + border.vertical() + padding.vertical(),
    };
    let radius = resolve_border_radius(style.border_radius.clone(), outer, style.font_size);
    (radius - left.max(top)).max(0.0)
}

/// Pushes `item`, clipped to the rounded `rect` where its corners need it.
pub(in crate::engine::layout) fn push_rounded(
    items: &mut Vec<DisplayItem>,
    item: DisplayItem,
    rect: RectF,
    radius: f32,
) {
    match corner_mask(&item, rect, radius) {
        Some(mask) => items.extend([mask, item, DisplayItem::EndMask { bounds: rect }]),
        None => items.push(item),
    }
}
