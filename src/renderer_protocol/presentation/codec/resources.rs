//! One-shot pixels of a presentation: images, retired image keys, glyph rasters and GPU canvases.

use super::*;
use crate::limits::{
    MAX_DECODED_IMAGE_BYTES, MAX_DECODED_IMAGE_DIMENSION, MAX_DECODED_IMAGE_PIXELS,
    MAX_GLYPH_RASTER_BYTES, MAX_GLYPH_RASTER_DIMENSION, MAX_GLYPH_RASTER_PIXELS, MAX_GLYPH_RASTERS,
    MAX_PRESENTED_GLYPH_BYTES, MAX_PRESENTED_IMAGES,
};
use crate::renderer_protocol::wire::charge;
use crate::renderer_protocol::{PresentedGpuCanvas, gpu};
use std::collections::HashSet;

pub(super) struct Resources {
    pub(super) images: Vec<PresentedImage>,
    pub(super) retired_image_keys: Vec<String>,
    pub(super) glyph_epoch: u64,
    pub(super) glyphs: Vec<PresentedGlyphRaster>,
    pub(super) gpu_canvases: Vec<PresentedGpuCanvas>,
}

/// Bounds and error texts for one kind of raster.
struct RasterLimits {
    dimension: u32,
    pixels: u64,
    bytes: usize,
    invalid_dimensions: &'static str,
    invalid_size: &'static str,
    invalid_pixels: &'static str,
}

const IMAGE: RasterLimits = RasterLimits {
    dimension: MAX_DECODED_IMAGE_DIMENSION,
    pixels: MAX_DECODED_IMAGE_PIXELS,
    bytes: MAX_DECODED_IMAGE_BYTES as usize,
    invalid_dimensions: "presented image dimensions",
    invalid_size: "presented image size",
    invalid_pixels: "presented image pixels",
};

const GLYPH: RasterLimits = RasterLimits {
    dimension: MAX_GLYPH_RASTER_DIMENSION,
    pixels: MAX_GLYPH_RASTER_PIXELS,
    bytes: MAX_GLYPH_RASTER_BYTES,
    invalid_dimensions: "glyph raster dimensions",
    invalid_size: "glyph raster size",
    invalid_pixels: "glyph raster pixels",
};

impl RasterLimits {
    fn allow(&self, width: u32, height: u32) -> bool {
        let sides = 1..=self.dimension;
        sides.contains(&width)
            && sides.contains(&height)
            && u64::from(width) * u64::from(height) <= self.pixels
    }

    fn byte_length(&self, width: u32, height: u32) -> Result<usize, ProtocolError> {
        let pixels = u64::from(width) * u64::from(height);
        usize::try_from(pixels.saturating_mul(4))
            .map_err(|_| ProtocolError::InvalidPayload(self.invalid_size))
    }

    fn decode(&self, reader: &mut WireReader<'_>) -> Result<DecodedImage, ProtocolError> {
        let width = reader.u32()?;
        let height = reader.u32()?;
        if !self.allow(width, height) {
            return Err(ProtocolError::InvalidPayload(self.invalid_dimensions));
        }
        let expected = self.byte_length(width, height)?;
        let bgra = reader.bytes(self.bytes)?;
        if bgra.len() != expected {
            return Err(ProtocolError::InvalidPayload(self.invalid_pixels));
        }
        Ok(DecodedImage {
            width,
            height,
            bgra: bgra.into(),
        })
    }
}

pub(super) fn validate(value: &RendererPresentation) -> Result<(), ProtocolError> {
    validate_glyph_rasters(value.glyph_epoch, &value.glyphs)?;
    validate_retired_keys(&value.retired_image_keys, &value.images)?;
    if value.images.len() > MAX_PRESENTED_IMAGES {
        return Err(ProtocolError::InvalidPayload("presented image count"));
    }
    Ok(())
}

pub(super) fn encode(
    writer: &mut WireWriter,
    value: &RendererPresentation,
) -> Result<(), ProtocolError> {
    writer.u32(value.images.len() as u32);
    for image in &value.images {
        writer.string(&image.url)?;
        encode_raster(writer, &image.image)?;
    }
    writer.u32(value.retired_image_keys.len() as u32);
    for key in &value.retired_image_keys {
        writer.string(key)?;
    }
    writer.u64(value.glyph_epoch);
    writer.u32(value.glyphs.len() as u32);
    for glyph in &value.glyphs {
        writer.u32(glyph.id);
        writer.bool(glyph.color);
        encode_raster(writer, &glyph.image)?;
    }
    gpu::encode(writer, &value.gpu_canvases)
}

fn encode_raster(writer: &mut WireWriter, image: &DecodedImage) -> Result<(), ProtocolError> {
    writer.u32(image.width);
    writer.u32(image.height);
    writer.bytes(&image.bgra)
}

pub(super) fn decode(reader: &mut WireReader<'_>) -> Result<Resources, ProtocolError> {
    let images = decode_images(reader)?;
    let retired_count = reader.count(MAX_PRESENTED_IMAGES, "retired image count")?;
    let retired_image_keys = reader.list(retired_count, |reader| reader.string(MAX_URL_BYTES))?;
    validate_retired_keys(&retired_image_keys, &images)?;
    Ok(Resources {
        images,
        retired_image_keys,
        glyph_epoch: reader.nonzero("glyph epoch")?,
        glyphs: decode_glyphs(reader)?,
        gpu_canvases: gpu::decode(reader)?,
    })
}

fn decode_images(reader: &mut WireReader<'_>) -> Result<Vec<PresentedImage>, ProtocolError> {
    let count = reader.count(MAX_PRESENTED_IMAGES, "presented image count")?;
    let mut images = Vec::with_capacity(count);
    let mut total = 0;
    for _ in 0..count {
        let url = reader.string(MAX_URL_BYTES)?;
        let image = IMAGE.decode(reader)?;
        charge(
            &mut total,
            image.bgra.len(),
            MAX_RENDERER_PRESENTATION_BYTES,
            "presented image budget",
        )?;
        images.push(PresentedImage { url, image });
    }
    Ok(images)
}

fn decode_glyphs(reader: &mut WireReader<'_>) -> Result<Vec<PresentedGlyphRaster>, ProtocolError> {
    let count = reader.count(MAX_GLYPH_RASTERS, "glyph raster count")?;
    let mut glyphs = Vec::with_capacity(count);
    let mut ids = HashSet::with_capacity(count);
    let mut total = 0;
    for _ in 0..count {
        let id = reader.u32()?;
        if id == 0 || !ids.insert(id) {
            return Err(ProtocolError::InvalidPayload("glyph raster identifier"));
        }
        let color = reader.bool()?;
        let image = GLYPH.decode(reader)?;
        charge(
            &mut total,
            image.bgra.len(),
            MAX_PRESENTED_GLYPH_BYTES,
            "glyph raster budget",
        )?;
        glyphs.push(PresentedGlyphRaster { id, image, color });
    }
    Ok(glyphs)
}

fn validate_retired_keys(keys: &[String], images: &[PresentedImage]) -> Result<(), ProtocolError> {
    if keys.len() > MAX_PRESENTED_IMAGES {
        return Err(ProtocolError::InvalidPayload("retired image count"));
    }
    let mut unique = HashSet::with_capacity(keys.len());
    if keys.iter().any(|key| {
        key.is_empty()
            || key.len() > MAX_URL_BYTES
            || !unique.insert(key)
            || images.iter().any(|image| image.url == *key)
    }) {
        return Err(ProtocolError::InvalidPayload("retired image key"));
    }
    Ok(())
}

fn validate_glyph_rasters(
    epoch: u64,
    glyphs: &[PresentedGlyphRaster],
) -> Result<(), ProtocolError> {
    if epoch == 0 {
        return Err(ProtocolError::InvalidPayload("glyph epoch"));
    }
    if glyphs.len() > MAX_GLYPH_RASTERS {
        return Err(ProtocolError::InvalidPayload("glyph raster count"));
    }
    let mut ids = HashSet::with_capacity(glyphs.len());
    let mut total = 0_usize;
    for glyph in glyphs {
        let expected = GLYPH.byte_length(glyph.image.width, glyph.image.height)?;
        if glyph.id == 0 || !ids.insert(glyph.id) || !valid_glyph_image(&glyph.image, expected) {
            return Err(ProtocolError::InvalidPayload("glyph raster"));
        }
        total = total
            .checked_add(expected)
            .ok_or(ProtocolError::InvalidPayload("glyph raster budget"))?;
    }
    if total > MAX_PRESENTED_GLYPH_BYTES {
        return Err(ProtocolError::InvalidPayload("glyph raster budget"));
    }
    Ok(())
}

fn valid_glyph_image(image: &DecodedImage, expected: usize) -> bool {
    GLYPH.allow(image.width, image.height)
        && expected <= MAX_GLYPH_RASTER_BYTES
        && image.bgra.len() == expected
}
