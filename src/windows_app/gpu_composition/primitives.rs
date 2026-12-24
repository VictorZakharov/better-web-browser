use super::*;
use better_web_browser::engine::{RectF, css::Color};

pub(super) fn rect(value: RectF, scroll: i32, scale: f32) -> D2D_RECT_F {
    let rect = super::super::paint_primitives::screen_rect(value, scroll, 0, scale);
    D2D_RECT_F {
        left: rect.left as f32,
        top: rect.top as f32,
        right: rect.right as f32,
        bottom: rect.bottom as f32,
    }
}

pub(super) fn color(value: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: f32::from(value.red) / 255.0,
        g: f32::from(value.green) / 255.0,
        b: f32::from(value.blue) / 255.0,
        a: f32::from(value.alpha) / 255.0,
    }
}

pub(super) fn image_rect(value: RectF, scroll: i32, scale: f32) -> D2D_RECT_F {
    let rect = super::super::paint_primitives::image_rect(
        value,
        (value.y * scale).round() as i32 - scroll,
        scale,
    );
    D2D_RECT_F {
        left: rect.left as f32,
        top: rect.top as f32,
        right: rect.right as f32,
        bottom: rect.bottom as f32,
    }
}

pub(super) fn solid(
    device: &Device,
    bounds: D2D_RECT_F,
    value: Color,
    radius: f32,
) -> Result<(), String> {
    if value.alpha == 0 || bounds.right <= bounds.left || bounds.bottom <= bounds.top {
        return Ok(());
    }
    let brush = unsafe { device.d2d.CreateSolidColorBrush(&color(value), None) }
        .map_err(|error| error.to_string())?;
    unsafe {
        if radius > 0.0 {
            let radius = radius
                .min((bounds.right - bounds.left) / 2.0)
                .min((bounds.bottom - bounds.top) / 2.0);
            device.d2d.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: bounds,
                    radiusX: radius,
                    radiusY: radius,
                },
                &brush,
            );
        } else {
            device.d2d.FillRectangle(&bounds, &brush);
        }
    }
    Ok(())
}

/// Paints the whole of `bitmap` over `bounds`, blending its pixels when their number differs
/// unless `pixelated`. An affine group may still resample a bitmap of the same size.
/// https://drafts.csswg.org/css-images-3/#the-image-rendering
pub(super) fn draw(device: &Device, bitmap: &ID2D1Bitmap1, bounds: D2D_RECT_F, pixelated: bool) {
    if bounds.right <= bounds.left || bounds.bottom <= bounds.top {
        return;
    }
    let size = unsafe { bitmap.GetPixelSize() };
    let across = (bounds.right - bounds.left) / size.width.max(1) as f32;
    let down = (bounds.bottom - bounds.top) / size.height.max(1) as f32;
    let interpolation = if pixelated || (across == 1.0 && down == 1.0) {
        D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR
    } else if across < 0.5 || down < 0.5 {
        // Four samples would skip pixels of a picture this much larger than its box.
        D2D1_INTERPOLATION_MODE_MULTI_SAMPLE_LINEAR
    } else {
        D2D1_INTERPOLATION_MODE_LINEAR
    };
    unsafe {
        device
            .d2d
            .DrawBitmap(bitmap, Some(&bounds), 1.0, interpolation, None, None);
    }
}
