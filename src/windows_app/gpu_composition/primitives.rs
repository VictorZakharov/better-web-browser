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

/// How `draw` resamples a bitmap whose pixels do not fall on the target's.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Sampling {
    /// An image: blends its pixels.
    Smooth,
    /// An image with `image-rendering: pixelated`.
    Pixelated,
    /// Ink rasterized for this device, such as a glyph. It blends only in a rotated or scaled
    /// group. In one that only moves it keeps to whole pixels, which keeps text sharp.
    Native,
}

impl Sampling {
    pub(super) fn image(pixelated: bool) -> Self {
        if pixelated {
            Self::Pixelated
        } else {
            Self::Smooth
        }
    }

    /// `scale` is the target pixels per bitmap pixel before the group's `[a, b, c, d, x, y]`.
    /// https://drafts.csswg.org/css-images-3/#the-image-rendering
    fn interpolation(self, scale: [f32; 2], group: [f32; 6]) -> D2D1_INTERPOLATION_MODE {
        let [a, b, c, d, x, y] = group;
        let same_size = scale == [1.0, 1.0] && [a, b, c, d] == [1.0, 0.0, 0.0, 1.0];
        let whole_pixels = x.fract() == 0.0 && y.fract() == 0.0;
        if self == Self::Pixelated || (same_size && (whole_pixels || self == Self::Native)) {
            D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR
        } else if scale[0] * a.hypot(b) < 0.5 || scale[1] * c.hypot(d) < 0.5 {
            // Four samples would skip pixels of a picture this much larger than its box.
            D2D1_INTERPOLATION_MODE_MULTI_SAMPLE_LINEAR
        } else {
            D2D1_INTERPOLATION_MODE_LINEAR
        }
    }
}

fn group_transform(device: &Device) -> [f32; 6] {
    let mut matrix = D2D1_LAYER_PARAMETERS1::default().maskTransform;
    unsafe {
        device.d2d.GetTransform(&mut matrix);
    }
    [
        matrix.M11, matrix.M12, matrix.M21, matrix.M22, matrix.M31, matrix.M32,
    ]
}

/// Clips to `bounds`. Outside a moved group its edges fall on whole pixels already.
pub(super) fn push_clip(device: &Device, bounds: &D2D_RECT_F) {
    let [a, b, c, d, x, y] = group_transform(device);
    let aligned = [a, b, c, d, x.fract(), y.fract()] == [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let edges = if aligned {
        D2D1_ANTIALIAS_MODE_ALIASED
    } else {
        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE
    };
    unsafe {
        device.d2d.PushAxisAlignedClip(bounds, edges);
    }
}

/// Paints the whole of `bitmap` over `bounds`.
pub(super) fn draw(device: &Device, bitmap: &ID2D1Bitmap1, bounds: D2D_RECT_F, sampling: Sampling) {
    if bounds.right <= bounds.left || bounds.bottom <= bounds.top {
        return;
    }
    let size = unsafe { bitmap.GetPixelSize() };
    let scale = [
        (bounds.right - bounds.left) / size.width.max(1) as f32,
        (bounds.bottom - bounds.top) / size.height.max(1) as f32,
    ];
    let interpolation = sampling.interpolation(scale, group_transform(device));
    unsafe {
        device
            .d2d
            .DrawBitmap(bitmap, Some(&bounds), 1.0, interpolation, None, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_blend_wherever_their_pixels_miss_the_targets() {
        const NEAREST: D2D1_INTERPOLATION_MODE = D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR;
        const LINEAR: D2D1_INTERPOLATION_MODE = D2D1_INTERPOLATION_MODE_LINEAR;
        const MANY: D2D1_INTERPOLATION_MODE = D2D1_INTERPOLATION_MODE_MULTI_SAMPLE_LINEAR;
        let still = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        let whole = [1.0, 0.0, 0.0, 1.0, 7.0, -3.0];
        let part = [1.0, 0.0, 0.0, 1.0, 7.25, 0.0];
        let turned = [0.0, 1.0, -1.0, 0.0, 0.0, 0.0];
        let small = [0.25, 0.0, 0.0, 0.25, 0.0, 0.0];
        for (scale, group, smooth, native) in [
            (1.0, still, NEAREST, NEAREST),
            (1.0, whole, NEAREST, NEAREST),
            (1.0, part, LINEAR, NEAREST),
            (1.0, turned, LINEAR, LINEAR),
            (1.0, small, MANY, MANY),
            (2.0, still, LINEAR, LINEAR),
            (0.3, still, MANY, MANY),
        ] {
            let mode = |sampling: Sampling| sampling.interpolation([scale; 2], group);
            assert_eq!(mode(Sampling::Smooth), smooth, "{scale} {group:?}");
            assert_eq!(mode(Sampling::Native), native, "{scale} {group:?}");
            assert_eq!(mode(Sampling::Pixelated), NEAREST, "{scale} {group:?}");
        }
    }
}
