//! Bounded ICC/CICP conversion using the project's existing pure-Rust CMS.

use super::{DecodeResult, RasterImage};
use moxcms::{
    CmsError, ColorProfile, DataColorSpace, Layout, ParsingOptions, TransformExecutor,
    TransformOptions,
};

const MAX_PROFILE_BYTES: usize = 4 * 1024 * 1024;
#[cfg(test)]
mod tests;

pub(super) fn apply_icc(image: &mut RasterImage, bytes: &[u8]) -> DecodeResult<()> {
    if bytes.len() > MAX_PROFILE_BYTES {
        return Err("ICC profile exceeds the image metadata budget".into());
    }
    let profile = ColorProfile::new_from_slice_with_options(
        bytes,
        ParsingOptions {
            max_profile_size: MAX_PROFILE_BYTES,
            max_allowed_clut_size: MAX_PROFILE_BYTES,
            max_allowed_trc_size: 65536,
        },
    )
    .map_err(|error| format!("parse image ICC profile: {error}"))?;
    apply_profile(image, &profile)
}

pub(super) fn apply_profile(image: &mut RasterImage, profile: &ColorProfile) -> DecodeResult<()> {
    let destination = ColorProfile::new_srgb();
    let (layout, components) = match profile.color_space {
        DataColorSpace::Rgb => (Layout::Rgb, 3),
        DataColorSpace::Gray => (Layout::Gray, 1),
        _ => return Err("image ICC profile does not describe RGB or grayscale pixels".into()),
    };
    if let Some(words) = &mut image.rgba16 {
        let transform = profile
            .create_transform_16bit(
                layout,
                &destination,
                Layout::Rgb,
                TransformOptions::default(),
            )
            .map_err(|error| format!("create precise image color transform: {error}"))?;
        transform_rows(words, image.width as usize, components, &*transform)
            .map_err(|error| format!("convert precise image colors: {error}"))?;
        super::precision::refresh_bytes(image);
        return Ok(());
    }
    // Row-sized scratch keeps color management from duplicating the entire image.
    // Alpha bypasses the transform: it is coverage, not an ICC color component.
    let transform = profile
        .create_transform_8bit(
            layout,
            &destination,
            Layout::Rgb,
            TransformOptions::default(),
        )
        .map_err(|error| format!("create image color transform: {error}"))?;
    transform_rows(
        &mut image.rgba,
        image.width as usize,
        components,
        &*transform,
    )
    .map_err(|error| format!("convert image colors: {error}"))
}

/// Replaces the colors of RGBA rows, reading the first `components` samples of each pixel.
fn transform_rows<T: Copy + Default>(
    pixels: &mut [T],
    width: usize,
    components: usize,
    transform: &dyn TransformExecutor<T>,
) -> Result<(), CmsError> {
    let mut source = vec![T::default(); width * components];
    let mut output = vec![T::default(); width * 3];
    for row in pixels.chunks_exact_mut(width * 4) {
        for (pixel, color) in row.chunks_exact(4).zip(source.chunks_exact_mut(components)) {
            color.copy_from_slice(&pixel[..components]);
        }
        transform.transform(&source, &mut output)?;
        for (pixel, color) in row.chunks_exact_mut(4).zip(output.chunks_exact(3)) {
            pixel[..3].copy_from_slice(color);
        }
    }
    Ok(())
}

pub(super) fn unpremultiply(image: &mut RasterImage) {
    super::unpremultiply_rgba(&mut image.rgba);
}
