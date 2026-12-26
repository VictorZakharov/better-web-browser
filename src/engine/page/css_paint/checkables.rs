//! Checkbox/radio appearance is renderer-owned ink, not a native text-entry child.
//! Geometry, checkedness, activation and accessibility remain in the DOM/layout.
use super::*;
use crate::engine::css::Color;
use crate::engine::{CheckableState, ControlKind, ControlSpec};
#[cfg(test)]
mod tests;

pub(super) fn descriptor(item: &DisplayItem) -> Option<String> {
    let DisplayItem::Control(spec) = item else {
        return None;
    };
    spec.checkable
        .filter(|state| state.appearance)
        .map(|state| {
            format!(
                "checkable:{:?}:{:?}:{state:?}",
                spec.kind,
                (spec.rect.width, spec.rect.height),
            )
        })
}

pub(super) fn raster(spec: &ControlSpec, width: u32, height: u32) -> Option<DecodedImage> {
    let state = spec.checkable.filter(|state| state.appearance)?;
    let mut pixels = Pixmap::new(width, height)?;
    let side = spec.rect.width.min(spec.rect.height);
    let shape = Shape {
        radio: spec.kind == ControlKind::Radio,
        x: (spec.rect.width - side) / 2.0,
        y: (spec.rect.height - side) / 2.0,
        side,
    };
    let transform = Transform::from_scale(
        width as f32 / spec.rect.width,
        height as f32 / spec.rect.height,
    );
    pixels.fill_path(
        &shape.outline()?,
        &solid_paint(background(&state)),
        skia::FillRule::Winding,
        transform,
        None,
    );
    let stroke = skia::Stroke {
        width: (side / 13.0).max(0.5),
        ..Default::default()
    };
    pixels.stroke_path(
        &shape.edge(stroke.width / 2.0)?,
        &solid_paint(border(&state)),
        &stroke,
        transform,
        None,
    );
    if is_selected(&state) {
        let paint = solid_paint(foreground(&state));
        if shape.radio {
            pixels.fill_path(
                &shape.dot()?,
                &paint,
                skia::FillRule::Winding,
                transform,
                None,
            );
        } else {
            let stroke = skia::Stroke {
                width: side * 0.14,
                line_cap: skia::LineCap::Round,
                line_join: skia::LineJoin::Round,
                ..Default::default()
            };
            let mark = shape.mark(state.indeterminate)?;
            pixels.stroke_path(&mark, &paint, &stroke, transform, None);
        }
    }
    Some(decoded_image(pixels))
}

fn is_selected(state: &CheckableState) -> bool {
    state.checked || state.indeterminate
}

fn accent(state: &CheckableState) -> Color {
    state.accent.unwrap_or(Color::rgb(0, 117, 255))
}

fn background(state: &CheckableState) -> Color {
    match (state.disabled, is_selected(state)) {
        (true, true) => Color::rgb(197, 197, 197),
        (true, false) => Color::rgb(239, 239, 239),
        (false, true) => accent(state),
        (false, false) => Color::WHITE,
    }
}

fn border(state: &CheckableState) -> Color {
    if state.disabled {
        Color::rgb(197, 197, 197)
    } else if is_selected(state) {
        accent(state)
    } else {
        Color::rgb(118, 118, 118)
    }
}

/// The color of the mark: black on a light accent.
fn foreground(state: &CheckableState) -> Color {
    let accent = accent(state);
    let luma =
        u32::from(accent.red) * 299 + u32::from(accent.green) * 587 + u32::from(accent.blue) * 114;
    if !state.disabled && luma > 150_000 {
        Color::BLACK
    } else {
        Color::WHITE
    }
}

/// A checkbox or radio button, square and centered in its control.
struct Shape {
    radio: bool,
    x: f32,
    y: f32,
    side: f32,
}

impl Shape {
    fn outline(&self) -> Option<skia::Path> {
        let Self { radio, x, y, side } = *self;
        if radio {
            skia::PathBuilder::from_circle(x + side / 2.0, y + side / 2.0, side / 2.0)
        } else {
            translated_round_rect(x, y, side, side, (side / 6.5).min(3.0))
        }
    }

    /// The outline moved in by `inset`, so that a stroke along it stays inside.
    fn edge(&self, inset: f32) -> Option<skia::Path> {
        let Self { radio, x, y, side } = *self;
        if radio {
            skia::PathBuilder::from_circle(
                x + side / 2.0,
                y + side / 2.0,
                (side / 2.0 - inset).max(0.0),
            )
        } else {
            translated_round_rect(
                x + inset,
                y + inset,
                side - inset * 2.0,
                side - inset * 2.0,
                (side / 6.5).min(3.0),
            )
        }
    }

    fn dot(&self) -> Option<skia::Path> {
        let Self { x, y, side, .. } = *self;
        PathBuilder::from_circle(x + side / 2.0, y + side / 2.0, side * 0.23)
    }

    fn mark(&self, indeterminate: bool) -> Option<skia::Path> {
        let Self { x, y, side, .. } = *self;
        let mut mark = PathBuilder::new();
        if indeterminate {
            mark.move_to(x + side * 0.23, y + side * 0.5);
            mark.line_to(x + side * 0.77, y + side * 0.5);
        } else {
            mark.move_to(x + side * 0.22, y + side * 0.5);
            mark.line_to(x + side * 0.43, y + side * 0.72);
            mark.line_to(x + side * 0.8, y + side * 0.25);
        }
        mark.finish()
    }
}

fn translated_round_rect(
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: f32,
) -> Option<skia::Path> {
    rounded_rect(width, height, radius)?.transform(Transform::from_translate(x, y))
}
