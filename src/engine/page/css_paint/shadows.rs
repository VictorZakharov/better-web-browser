//! CSS box-shadow masks: tiny-skia coverage under a Gaussian blur, computed from the shape
//! (`rounded_blur`) or, for a slight blur around very large corners, with image's filter.
//! Sigma is half the blur radius (CSS Backgrounds 3 §6.1.2), not a custom kernel.
use super::*;
use image::{ImageBuffer, Luma};
mod rounded_blur;
use rounded_blur::RoundedBlur;
type Alpha = ImageBuffer<Luma<f32>, Vec<f32>>;

fn mask(width: u32, height: u32, rect: RectF, radius: f32) -> Option<skia::Mask> {
    let mut mask = skia::Mask::new(width, height)?;
    if rect.width > 0.0 && rect.height > 0.0 {
        mask.fill_path(
            &rounded_rect(rect.width, rect.height, radius)?,
            skia::FillRule::Winding,
            true,
            Transform::from_translate(rect.x, rect.y),
        );
    }
    Some(mask)
}

pub(super) fn raster(item: &DisplayItem, width: u32, height: u32) -> Option<DecodedImage> {
    let DisplayItem::CssBoxShadow {
        bounds,
        edge,
        offset,
        blur,
        spread,
        radius,
        color,
        inset,
    } = item
    else {
        return None;
    };
    let scale = width as f32 / bounds.width;
    let (blur, spread, radius) = (blur * scale, spread * scale, radius * scale);
    let offset = offset.map(|value| value * scale);
    // Bound the clip mask and output, and reject pathological blurs.
    if blur > 1024.0 || u64::from(width) * u64::from(height) * 5 > MAX_PAINT_BYTES as u64 {
        return None;
    }
    let local = RectF {
        x: (edge.x - bounds.x) * scale,
        y: (edge.y - bounds.y) * scale,
        width: edge.width * scale,
        height: edge.height * scale,
    };
    let growth = if *inset { -spread } else { spread };
    let shape = RectF {
        x: local.x + offset[0] - growth,
        y: local.y + offset[1] - growth,
        width: (local.width + 2.0 * growth).max(0.0),
        height: (local.height + 2.0 * growth).max(0.0),
    };
    let shape_radius = spread_radius(radius, growth);
    let columns = width as usize;
    let mut blurred = Blurred::new(shape, shape_radius, blur, width, height)?;
    let clip = mask(width, height, local, radius)?;
    let mut bgra = vec![0u8; columns * height as usize * 4];
    let mut shadow = vec![0.0; columns];
    for y in 0..height as usize {
        let changed = blurred.row(y, &mut shadow);
        let clip_row = |y: usize| &clip.data()[y * columns..][..columns];
        let (finished, rest) = bgra.split_at_mut(y * columns * 4);
        let output = &mut rest[..columns * 4];
        if !changed && clip_row(y) == clip_row(y - 1) {
            output.copy_from_slice(&finished[(y - 1) * columns * 4..]);
            continue;
        }
        for ((target, shadow), clip) in output
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(&shadow)
            .zip(clip_row(y))
        {
            let coverage = f32::from(*clip) / 255.0;
            let alpha = if *inset {
                (1.0 - shadow) * coverage
            } else {
                shadow * (1.0 - coverage)
            };
            let opacity = alpha.clamp(0.0, 1.0) * f32::from(color.alpha);
            target[0] = (f32::from(color.blue) * opacity / 255.0).round() as u8;
            target[1] = (f32::from(color.green) * opacity / 255.0).round() as u8;
            target[2] = (f32::from(color.red) * opacity / 255.0).round() as u8;
            target[3] = opacity.round() as u8;
        }
    }
    Some(DecodedImage {
        width,
        height,
        bgra: bgra.into(),
    })
}

/// The coverage of a blurred shape, computed row by row or filtered beforehand.
enum Blurred {
    Analytic(RoundedBlur),
    Filtered(Alpha),
}

impl Blurred {
    fn new(shape: RectF, radius: f32, blur: f32, width: u32, height: u32) -> Option<Self> {
        let analytic = (blur > 0.0)
            .then(|| RoundedBlur::new(shape, radius, blur / 2.0, width as usize))
            .flatten();
        Some(match analytic {
            Some(blur) => Self::Analytic(blur),
            None => Self::Filtered(filter(shape, radius, blur, width, height)?),
        })
    }

    /// Writes row `y`. Returns false when it equals the row above.
    fn row(&mut self, y: usize, shadow: &mut [f32]) -> bool {
        match self {
            Self::Analytic(blur) => blur.row(y, shadow),
            Self::Filtered(alpha) => {
                let columns = shadow.len();
                shadow.copy_from_slice(&alpha.as_raw()[y * columns..][..columns]);
                true
            }
        }
    }
}

/// The coverage of `shape` under a blur of radius `blur`, filtered pixel by pixel.
fn filter(shape: RectF, radius: f32, blur: f32, width: u32, height: u32) -> Option<Alpha> {
    // The filter repeats the image's edge, so let the blur run out before it.
    let padding = (blur * 1.5).ceil() as u32;
    let work_width = width.checked_add(padding.checked_mul(2)?)?;
    let work_height = height.checked_add(padding.checked_mul(2)?)?;
    // Three float alpha planes plus masks/output are temporary. Bound that cost
    // independently of the retained BGRA cache.
    if work_width > MAX_DECODED_IMAGE_DIMENSION
        || work_height > MAX_DECODED_IMAGE_DIMENSION
        || u64::from(work_width) * u64::from(work_height) * 20 > MAX_PAINT_BYTES as u64
    {
        return None;
    }
    let shape = RectF {
        x: shape.x + padding as f32,
        y: shape.y + padding as f32,
        ..shape
    };
    let coverage = mask(work_width, work_height, shape, radius)?
        .data()
        .iter()
        .map(|value| f32::from(*value) / 255.0)
        .collect();
    let alpha = Alpha::from_raw(work_width, work_height, coverage)?;
    if blur <= 0.0 {
        return Some(alpha);
    }
    let blurred = image::imageops::blur(&alpha, blur / 2.0);
    Some(image::imageops::crop_imm(&blurred, padding, padding, width, height).to_image())
}

fn spread_radius(radius: f32, spread: f32) -> f32 {
    if radius <= 0.0 {
        return 0.0;
    }
    if spread > radius {
        radius + spread * (1.0 - (1.0 - radius / spread).powi(3))
    } else {
        (radius + spread).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::css::Color;
    fn item(inset: bool, blur: f32, spread: f32) -> DisplayItem {
        let bounds = if inset {
            RectF {
                x: 0.0,
                y: 0.0,
                width: 20.0,
                height: 20.0,
            }
        } else {
            RectF {
                x: -10.0,
                y: -10.0,
                width: 40.0,
                height: 40.0,
            }
        };
        DisplayItem::CssBoxShadow {
            bounds,
            edge: RectF {
                x: 0.0,
                y: 0.0,
                width: 20.0,
                height: 20.0,
            },
            offset: [0.0; 2],
            blur,
            spread,
            radius: 0.0,
            color: Color::rgb(255, 0, 0),
            inset,
        }
    }
    fn px(image: &DecodedImage, x: usize, y: usize) -> &[u8] {
        &image.bgra[(y * image.width as usize + x) * 4..][..4]
    }
    #[test]
    fn inset_spread_paints_inside_padding_edge_and_keeps_center_clear() {
        let image = raster(&item(true, 0.0, 2.0), 20, 20).unwrap();
        assert_eq!(px(&image, 0, 10), &[0, 0, 255, 255]);
        assert_eq!(px(&image, 2, 10), &[0, 0, 0, 0]);
        assert_eq!(px(&image, 10, 10), &[0, 0, 0, 0]);
    }
    #[test]
    fn outer_spread_knocks_out_original_border_box() {
        let image = raster(&item(false, 0.0, 3.0), 40, 40).unwrap();
        assert_eq!(px(&image, 8, 20), &[0, 0, 255, 255]);
        assert_eq!(px(&image, 10, 20), &[0, 0, 0, 0]);
        assert_eq!(px(&image, 6, 20), &[0, 0, 0, 0]);
    }
    #[test]
    fn gaussian_shadow_is_soft_and_premultiplied() {
        let image = raster(&item(true, 6.0, 0.0), 20, 20).unwrap();
        assert!(px(&image, 0, 10)[3] > px(&image, 4, 10)[3]);
        assert!(px(&image, 4, 10)[3] > px(&image, 10, 10)[3]);
        assert!(image.bgra.chunks_exact(4).all(|pixel| pixel[2] <= pixel[3]));
    }
    #[test]
    fn extreme_filter_or_working_set_is_omitted_before_allocation() {
        assert!(raster(&item(true, 2048.0, 0.0), 20, 20).is_none());
        assert!(raster(&item(true, 10.0, 0.0), 8000, 8000).is_none());
    }
    #[test]
    fn the_shape_s_blur_matches_filtering_its_pixels() {
        const FINER: f32 = 4.0;
        // Filtering a finer image and averaging it leaves little of the filter's own error.
        let filtered = |[x, y, width, height]: [f32; 4], radius, blur| {
            let finer = RectF {
                x: x * FINER,
                y: y * FINER,
                width: width * FINER,
                height: height * FINER,
            };
            let fine = filter(finer, radius * FINER, blur * FINER, 160, 120).unwrap();
            move |x: u32, y: u32| {
                let cells = (0..16).map(|cell| (x * 4 + cell % 4, y * 4 + cell / 4));
                cells.map(|(x, y)| fine.get_pixel(x, y).0[0]).sum::<f32>() / 16.0
            }
        };
        for shape in [
            [8.0, 6.0, 25.0, 18.0],
            [8.4, 6.7, 3.3, 20.1],
            [-9.0, -7.0, 40.0, 40.0],
            [15.0, 15.0, 0.0, 10.0],
        ] {
            for (radius, blur) in [(0.0, 1.0), (3.0, 1.0), (50.0, 3.0), (6.0, 9.0), (0.0, 30.0)] {
                let expected = filtered(shape, radius, blur);
                let [x, y, width, height] = shape;
                let rect = RectF {
                    x,
                    y,
                    width,
                    height,
                };
                let mut blurred = RoundedBlur::new(rect, radius, blur / 2.0, 40).unwrap();
                let mut row = vec![0.0; 40];
                for y in 0..30 {
                    blurred.row(y, &mut row);
                    for (x, value) in row.iter().enumerate() {
                        let expected = expected(x as u32, y as u32);
                        assert!(
                            (value - expected).abs() < 0.02,
                            "{shape:?} radius {radius} blur {blur} at {x},{y}: {value} for {expected}"
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn a_window_sized_vignette_on_a_4k_display_is_painted() {
        let (width, height) = (3840.0, 2160.0);
        let bounds = RectF {
            x: 0.0,
            y: 0.0,
            width,
            height,
        };
        let mut vignette = item(true, 240.0, 0.0);
        if let DisplayItem::CssBoxShadow {
            bounds: area, edge, ..
        } = &mut vignette
        {
            (*area, *edge) = (bounds, bounds);
        }
        let image = raster(&vignette, 3840, 2160).unwrap();
        // Half of the blur reaches in at an edge, three quarters where two meet.
        assert!((126..=129).contains(&px(&image, 0, 1080)[3]));
        assert!((190..=193).contains(&px(&image, 0, 0)[3]));
        assert_eq!(px(&image, 1920, 1080), &[0, 0, 0, 0]);
    }
}
