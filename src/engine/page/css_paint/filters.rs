//! Pixels of images derived by CSS `filter`.
use super::*;
use crate::engine::layout::block::filter::{ImageFilter, is_filtered_image_key};
use image::{ImageBuffer, Rgba, imageops};
use std::borrow::Cow;

#[cfg(test)]
mod tests;

/// What a retained filtered image was derived from.
#[derive(Debug)]
pub(in crate::engine::page) struct Derivation {
    source: std::sync::Arc<[u8]>,
    size: (u32, u32),
}

impl Page {
    /// Derives the filtered images `layout` paints and retires the others. Runs after inline SVGs
    /// have been rasterized at their painted size, since they can be sources.
    pub(crate) fn prepare_filtered_images(&mut self, layout: &LayoutOutput) {
        let mut wanted = HashMap::new();
        let scale = self.media_environment.resolution_dppx.clamp(0.1, 4.0);
        collect(&layout.items, scale, &mut wanted);
        if wanted.is_empty() && self.filter_sources.is_empty() {
            return;
        }
        self.images
            .retain(|key, _| !is_filtered_image_key(key) || wanted.contains_key(key));
        self.filter_sources
            .retain(|key, _| wanted.contains_key(key));
        // A nested filter's key contains its source's, so shorter keys never depend on longer.
        let mut ordered: Vec<_> = wanted.into_iter().collect();
        ordered.sort_by(|(a, _), (b, _)| (a.len(), a).cmp(&(b.len(), b)));
        for (key, painted) in ordered {
            self.prepare_filtered_image(key, painted);
        }
    }

    fn prepare_filtered_image(&mut self, key: String, painted: (u32, u32)) {
        let Some((filter, source)) = ImageFilter::parse(&key) else {
            return;
        };
        let Some(source) = self.images.get(source) else {
            // The source may still be loading, or have been withdrawn.
            self.images.remove(&key);
            self.filter_sources.remove(&key);
            return;
        };
        // Pixels beyond the painted size would only take from the document's image budget.
        let size = if painted.0 < source.width && painted.1 < source.height {
            painted
        } else {
            (source.width, source.height)
        };
        if self.images.contains_key(&key)
            && self.filter_sources.get(&key).is_some_and(|known| {
                known.size == size && std::sync::Arc::ptr_eq(&known.source, &source.bgra)
            })
        {
            return;
        }
        let pixels = source.bgra.clone();
        // An image that does not fit is asked for again by every layout, so find out first.
        let result = super::media::admit_decoded_image(
            &self.images,
            &key,
            filter.derived_bytes(size.0, size.1),
        )
        .and_then(|()| {
            let source = sized(source, size);
            derive(&filter, &source).ok_or_else(|| "filter is too large".to_string())
        })
        .and_then(|image| {
            super::media::install_initial_decoded_image(&mut self.images, key.clone(), image)
        });
        match result {
            Ok(()) => {
                self.image_updates.insert(key.clone());
                self.filter_sources.insert(
                    key,
                    Derivation {
                        source: pixels,
                        size,
                    },
                );
            }
            Err(error) => {
                self.images.remove(&key);
                self.filter_sources.remove(&key);
                let diagnostic = format!("filtered image omitted: {error}");
                if !self.diagnostics.contains(&diagnostic) {
                    self.diagnostics.push(diagnostic);
                }
            }
        }
    }
}

/// Filtered image keys with the largest device size their source is painted at.
fn collect(items: &[DisplayItem], scale: f32, wanted: &mut HashMap<String, (u32, u32)>) {
    for item in items {
        let (mut rect, mut key) = match item {
            DisplayItem::Image { url, rect, .. } => (*rect, url.as_str()),
            DisplayItem::BackgroundImage { url, tile_rect, .. } => (*tile_rect, url.as_str()),
            _ => continue,
        };
        while let Some((filter, source)) = ImageFilter::parse(key) {
            rect = filter.source_rect(rect);
            let pixels = |length: f32| (length * scale).ceil().max(1.0) as u32;
            let painted = wanted.entry(key.to_owned()).or_default();
            painted.0 = painted.0.max(pixels(rect.width));
            painted.1 = painted.1.max(pixels(rect.height));
            key = source;
        }
    }
}

fn sized(source: &DecodedImage, (width, height): (u32, u32)) -> Cow<'_, DecodedImage> {
    if (width, height) == (source.width, source.height) {
        return Cow::Borrowed(source);
    }
    let Some(pixels) =
        image::ImageBuffer::<Rgba<u8>, _>::from_raw(source.width, source.height, &source.bgra[..])
    else {
        return Cow::Borrowed(source);
    };
    let resized = imageops::resize(&pixels, width, height, imageops::FilterType::Triangle);
    Cow::Owned(DecodedImage {
        width,
        height,
        bgra: resized.into_raw().into(),
    })
}

fn derive(filter: &ImageFilter, source: &DecodedImage) -> Option<DecodedImage> {
    match filter {
        ImageFilter::Color(operations) => {
            let steps: Vec<_> = operations
                .iter()
                .map(|operation| operation.prepare())
                .collect::<Option<_>>()?;
            let mut bgra = source.bgra.to_vec();
            // Artwork repeats colors in runs; the last result saves most of the matrix work.
            let mut last = ([0; 4], [0; 4]);
            for pixel in bgra.chunks_exact_mut(4) {
                let input = [pixel[0], pixel[1], pixel[2], pixel[3]];
                if input != last.0 {
                    last = (input, filter_pixel(&steps, input));
                }
                pixel.copy_from_slice(&last.1);
            }
            Some(DecodedImage {
                width: source.width,
                height: source.height,
                bgra: bgra.into(),
            })
        }
        ImageFilter::Blur {
            deviation,
            padding,
            shadow,
        } => blur(source, *deviation, *padding, *shadow),
    }
}

fn filter_pixel(
    steps: &[crate::engine::css::filter_functions::color::Step],
    [blue, green, red, alpha]: [u8; 4],
) -> [u8; 4] {
    if alpha == 0 {
        return [0; 4];
    }
    let opacity = f64::from(alpha);
    let mut value = [
        f64::from(red) / opacity,
        f64::from(green) / opacity,
        f64::from(blue) / opacity,
        opacity / 255.0,
    ];
    for step in steps {
        value = step.apply(value);
    }
    let channel = |value: f64| (value * 255.0).round() as u8;
    [
        channel(value[2] * value[3]),
        channel(value[1] * value[3]),
        channel(value[0] * value[3]),
        channel(value[3]),
    ]
}

fn blur(
    source: &DecodedImage,
    deviation: f32,
    padding: [f32; 2],
    shadow: Option<crate::engine::css::Color>,
) -> Option<DecodedImage> {
    let deviation = deviation * source.width as f32;
    let left = (padding[0] * source.width as f32).round() as u32;
    let top = (padding[1] * source.height as f32).round() as u32;
    let width = source.width.checked_add(left.checked_mul(2)?)?;
    let height = source.height.checked_add(top.checked_mul(2)?)?;
    // The blur works in floating point, twice, on four channels.
    if width > MAX_DECODED_IMAGE_DIMENSION
        || height > MAX_DECODED_IMAGE_DIMENSION
        || deviation > 512.0
        || u64::from(width) * u64::from(height) * 32 > MAX_PAINT_BYTES as u64
    {
        return None;
    }
    let mut plane = ImageBuffer::<Rgba<f32>, Vec<f32>>::new(width, height);
    for (index, pixel) in source.bgra.chunks_exact(4).enumerate() {
        let (x, y) = (
            index as u32 % source.width + left,
            index as u32 / source.width + top,
        );
        let alpha = f32::from(pixel[3]) / 255.0;
        let value = match shadow {
            Some(color) => {
                let alpha = alpha * f32::from(color.alpha) / 255.0;
                [color.blue, color.green, color.red]
                    .map(|channel| f32::from(channel) / 255.0 * alpha)
                    .into_iter()
                    .chain([alpha])
                    .collect::<Vec<_>>()
            }
            None => pixel
                .iter()
                .map(|value| f32::from(*value) / 255.0)
                .collect(),
        };
        plane.put_pixel(x, y, Rgba([value[0], value[1], value[2], value[3]]));
    }
    let plane = if deviation >= 0.01 {
        imageops::blur(&plane, deviation)
    } else {
        plane
    };
    let bgra: Vec<u8> = plane
        .as_raw()
        .iter()
        .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect();
    Some(DecodedImage {
        width,
        height,
        bgra: bgra.into(),
    })
}
