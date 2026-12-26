//! Bounded serialization of the Canvas-owned sRGB bitmap via the existing image codecs.

use super::binding_helpers::argument_id;
use super::*;
use image::{DynamicImage, ImageBuffer, ImageFormat, Rgba};
use std::io::Cursor;

mod bands;
mod clip_mask;
mod composite;
mod composite_layer;
mod coverage;
mod coverage_storage;
pub(in crate::engine::script) mod curves;
pub(in crate::engine::script) mod decode_task;
pub(in crate::engine::script) mod element_images;
mod fill;
mod filter_color;
mod filter_gaussian;
pub(in crate::engine::script) mod filter_parser;
mod glyph_paint;
mod gradient_mask;
pub(in crate::engine::script) mod hidden_rgb;
pub(in crate::engine::script) mod image_paint;
mod image_resize;
pub(in crate::engine::script) mod later;
mod mask_cache;
mod owned;
mod owned_pixels;
mod packed_geometry;
mod path;
pub(in crate::engine::script) mod path_batch;
mod path_shader;
mod pattern_mask;
mod pool;
mod raster_clip;
mod rectangle;
mod shader_mask;
mod shadow;
mod shadow_path;
mod solid_mask;
mod solid_path;
mod source_layer;
mod stroke_outline;
mod svg_path;
pub(in crate::engine::script) mod tape;
#[cfg(windows)]
pub(in crate::engine::script) mod text;
pub(crate) mod webgl;
pub(crate) mod webgpu;

use crate::limits::MAX_CANVAS_PIXELS;
const MAX_ENCODED_BYTES: usize = 24 * 1024 * 1024;

pub(super) use owned::painter as owned_painter;

type Painter = fn(&[JsValue]) -> JsValue;

/// Operations that depend on nothing but their arguments.
const PAINTERS: &[(&str, Painter)] = &[
    ("canvasResizeImage", image_resize::resize),
    ("canvasFilterColor", filter_color::paint),
    ("canvasFilterParse", filter_parser::worker),
    ("canvasFilterGaussian", filter_gaussian::paint),
    ("canvasPaintRectangle", rectangle::paint),
    ("canvasPaintGradientPath", gradient_mask::paint_path),
    ("canvasPaintPatternPath", pattern_mask::paint_path),
    ("canvasClipMask", clip_mask::paint),
    ("canvasTextEnvironment", worker_text_environment),
    ("canvasSvgPathSegments", svg_path::segments),
    ("canvasPaintSourceLayer", source_layer::paint),
    ("canvasPaintShadowPath", shadow_path::paint),
    ("canvasPaintGlyphs", glyph_paint::paint),
    ("canvasPaintGlyphShadow", glyph_paint::shadow::paint),
    ("canvasCompositeLayer", composite_layer::paint),
    ("canvasPaintGradientMask", gradient_mask::paint),
    ("canvasPaintPatternMask", pattern_mask::paint),
    ("canvasPaintSolidMask", solid_mask::paint),
    ("canvasPaintSolidPath", solid_path::paint),
    ("canvasCurvePoints", curves::points),
    ("canvasStrokeMask", path::stroke_mask),
    ("canvasFillMask", fill::mask),
    ("canvasStrokeContains", path::stroke_contains),
    ("canvasShadowLayer", shadow::render),
    ("canvasTextAvailable", |_| JsValue::Boolean(cfg!(windows))),
];

pub(super) fn canvas_host_call(operation: &str, args: &[JsValue]) -> JsResult<Option<JsValue>> {
    if let Some((_, paint)) = PAINTERS.iter().find(|(name, _)| *name == operation) {
        return Ok(Some(paint(args)));
    }
    #[cfg(windows)]
    if let Some(value) = text::dispatch(operation, args)? {
        return Ok(Some(value));
    }
    match operation {
        "canvasDecode" => decode_image(args).map(Some),
        "canvasEncode" => encode_bitmap(args).map(Some),
        _ => Ok(None),
    }
}

/// A worker has no element or root style. CSS's non-element root size is initial.
fn worker_text_environment(_: &[JsValue]) -> JsValue {
    JsValue::Array(vec![
        JsValue::from(300),
        JsValue::from(150),
        JsValue::from(16),
        JsValue::from("ltr".to_owned()),
        JsValue::from(String::new()),
    ])
}

fn decode_image(args: &[JsValue]) -> JsResult<JsValue> {
    let Some(request) = decode_task::Request::read(args) else {
        return Err(JsNativeError::typ()
            .with_message("ImageBitmap decoding requires an image byte array")
            .into());
    };
    Ok(request.decode())
}

fn encode_bitmap(args: &[JsValue]) -> JsResult<JsValue> {
    let width = argument_id(args, 1);
    let height = argument_id(args, 2);
    let Some(pixel_count) = (width as usize).checked_mul(height as usize) else {
        return Ok(JsValue::Null);
    };
    if pixel_count == 0 || pixel_count > MAX_CANVAS_PIXELS {
        return Ok(JsValue::Null);
    }
    let Some(pixels) = args.get(5).and_then(JsValue::as_bytes) else {
        return Err(JsNativeError::typ()
            .with_message("Canvas encoding requires an RGBA byte array")
            .into());
    };
    if pixels.len() != pixel_count * 4 {
        return Err(JsNativeError::typ()
            .with_message("Canvas RGBA dimensions do not match the bitmap")
            .into());
    }
    let requested_type = args.get(3).map(JsValue::string_value).unwrap_or_default();
    let mime = match requested_type.to_ascii_lowercase().as_str() {
        "image/jpeg" => "image/jpeg",
        "image/webp" => "image/webp",
        _ => "image/png",
    };
    let quality = args.get(4).and_then(JsValue::as_number);
    let Some(bytes) = encode(width, height, pixels, mime, quality) else {
        return Ok(JsValue::Null);
    };
    Ok(JsValue::Array(vec![
        JsValue::from(mime.to_string()),
        JsValue::Bytes(bytes),
    ]))
}

#[cfg(test)]
fn decode(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    decode_with_options(bytes, Default::default())
}

#[cfg(test)]
fn decode_with_options(
    bytes: &[u8],
    options: crate::engine::image_decode::DecodeOptions,
) -> Option<(u32, u32, Vec<u8>)> {
    decode_raster(bytes, options, false).map(|image| (image.width, image.height, image.rgba))
}

fn decode_raster(
    bytes: &[u8],
    options: crate::engine::image_decode::DecodeOptions,
    precise: bool,
) -> Option<crate::engine::image_decode::RasterImage> {
    if bytes.is_empty() || bytes.len() > MAX_ENCODED_BYTES {
        return None;
    }
    if crate::engine::page::looks_like_svg_image(bytes) {
        let image = crate::engine::page::decode_svg_image_with_limits(
            bytes,
            "Canvas SVG",
            crate::engine::image_decode::DecodeLimits::CANVAS,
        )
        .ok()?;
        let mut rgba = image.bgra.to_vec();
        for pixel in rgba.chunks_exact_mut(4) {
            let alpha = u32::from(pixel[3]);
            if alpha == 0 {
                pixel[..3].fill(0);
            } else {
                let blue = u32::from(pixel[0]);
                let green = u32::from(pixel[1]);
                let red = u32::from(pixel[2]);
                let unpremultiply = |channel: u32| {
                    (channel * 255 + alpha / 2)
                        .checked_div(alpha)
                        .unwrap_or(0)
                        .min(255) as u8
                };
                pixel[0] = unpremultiply(red);
                pixel[1] = unpremultiply(green);
                pixel[2] = unpremultiply(blue);
            }
        }
        return crate::engine::image_decode::RasterImage::new(
            image.width,
            image.height,
            rgba,
            crate::engine::image_decode::DecodeLimits::CANVAS,
        )
        .ok();
    }
    let decode = if precise {
        crate::engine::image_decode::decode_precise
    } else {
        crate::engine::image_decode::decode
    };
    decode(
        bytes,
        crate::engine::image_decode::DecodeLimits::CANVAS,
        options,
    )
    .ok()
}

fn encode(
    width: u32,
    height: u32,
    pixels: &[u8],
    mime: &str,
    quality: Option<f64>,
) -> Option<Vec<u8>> {
    let image = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(width, height, pixels.to_vec())?;
    let mut output = Vec::new();
    let result = match mime {
        "image/jpeg" => {
            let quality = quality
                .filter(|value| value.is_finite() && (0.0..=1.0).contains(value))
                .unwrap_or(0.92);
            let rgb = DynamicImage::ImageRgba8(image).to_rgb8();
            image::codecs::jpeg::JpegEncoder::new_with_quality(
                &mut output,
                (quality * 100.0).round() as u8,
            )
            .encode(&rgb, width, height, image::ExtendedColorType::Rgb8)
        }
        "image/webp" => DynamicImage::ImageRgba8(image)
            .write_to(&mut Cursor::new(&mut output), ImageFormat::WebP),
        _ => DynamicImage::ImageRgba8(image)
            .write_to(&mut Cursor::new(&mut output), ImageFormat::Png),
    };
    result.ok()?;
    (output.len() <= MAX_ENCODED_BYTES).then_some(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_actual_rgba_pixels_to_supported_image_formats() {
        let pixels = [255, 0, 0, 255, 0, 0, 255, 255];
        for mime in ["image/png", "image/jpeg", "image/webp"] {
            let encoded = encode(2, 1, &pixels, mime, Some(1.0)).unwrap();
            let decoded = image::load_from_memory(&encoded).unwrap();
            assert_eq!((decoded.width(), decoded.height()), (2, 1));
            if mime != "image/jpeg" {
                assert_eq!(decoded.to_rgba8().into_raw(), pixels);
            }
        }
    }

    #[test]
    fn rejects_zero_or_mismatched_bitmaps() {
        let args = [
            JsValue::from("canvasEncode".to_string()),
            JsValue::from(1.0),
            JsValue::from(1.0),
            JsValue::from("image/png".to_string()),
            JsValue::from(0.9),
            JsValue::Bytes(vec![1, 2, 3]),
        ];
        assert!(canvas_host_call("canvasEncode", &args).is_err());
        assert!(encode(0, 1, &[], "image/png", None).is_none());
    }

    #[test]
    fn decodes_encoded_pixels_and_rejects_invalid_sources() {
        let pixels = [9, 44, 201, 255];
        let encoded = encode(1, 1, &pixels, "image/png", None).unwrap();
        assert_eq!(decode(&encoded), Some((1, 1, pixels.to_vec())));
        assert!(decode(&[]).is_none());
        assert!(decode(b"not an image").is_none());
    }

    #[test]
    fn decodes_svg_into_straight_alpha_canvas_pixels() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="1"><rect width="1" height="1" fill="#f00"/></svg>"##;
        let (width, height, rgba) = decode(svg).unwrap();
        assert_eq!((width, height), (2, 1));
        assert_eq!(&rgba[..4], &[255, 0, 0, 255]);
        assert_eq!(&rgba[4..], &[0, 0, 0, 0]);
    }
}
