//! Canvas text uses the page renderer's OpenType shaper, not synthetic glyph boxes.
//! Font bitmaps stay inside the renderer process and are bounded before V8 receives them.

use super::*;
use crate::engine::FontSpec;
use crate::engine::font::shaping::{FontCatalog, ShapeOptions, ShapedGlyph, TextShaper};
use raster::{Device, Shape};
use std::cell::RefCell;
use std::collections::HashMap;
use swash::scale::{
    ScaleContext,
    image::{Content, Image},
};
const MAX_TEXT_BYTES: usize = 16 * 1024;
const MAX_TEXT_GLYPHS: usize = 4096;
const MAX_TEXT_RASTER_BYTES: usize = 16 * 1024 * 1024;
mod glyph_cache;
mod raster;
mod run_cache;

thread_local! {
    static FONTS: RefCell<CanvasTextFonts> = RefCell::new(CanvasTextFonts::new());
}

pub(in crate::engine::script) struct CanvasTextFonts {
    catalog: FontCatalog,
    shaper: TextShaper,
    scale: ScaleContext,
    font_keys: HashMap<(u64, u32), swash::CacheKey>,
    glyph_cache: glyph_cache::GlyphCache,
    run_cache: run_cache::RunCache,
}

impl CanvasTextFonts {
    fn new() -> Self {
        Self {
            catalog: FontCatalog::new(),
            shaper: TextShaper::default(),
            scale: ScaleContext::new(),
            font_keys: HashMap::new(),
            glyph_cache: Default::default(),
            run_cache: Default::default(),
        }
    }

    fn run(
        &mut self,
        text: &str,
        spec: &FontSpec,
        stroke_width: Option<f32>,
        options: &ShapeOptions,
        device: Option<Device>,
    ) -> JsValue {
        let key = run_cache::RunKey::new(text, spec, stroke_width, options, device);
        if let Some(value) = self.run_cache.get(&key) {
            return value;
        }
        let shape = match device {
            Some(device) => device.shape(spec.size, stroke_width),
            None => Some(Shape::unscaled(spec.size, stroke_width)),
        };
        let Some(shape) = shape else {
            return JsValue::Null;
        };
        let shaped = self
            .shaper
            .shape_with_options(&mut self.catalog, text, spec, options);
        let baseline = shaped
            .glyphs
            .first()
            .map_or(spec.size * 0.9, |glyph| glyph.baseline);
        let unscaled = Shape::unscaled(spec.size, stroke_width);
        let glyphs = self.glyph_pictures(shaped.glyphs, baseline, [shape, unscaled], device);
        let Some(glyphs) = glyphs else {
            return JsValue::Null;
        };
        let value = JsValue::Array(vec![
            JsValue::from(f64::from(shaped.width)),
            JsValue::from(f64::from(baseline)),
            JsValue::from(f64::from((shaped.height - baseline).max(0.0))),
            JsValue::Array(glyphs),
        ]);
        self.run_cache.insert(key, &value);
        value
    }

    /// The pictures of a run's glyphs. `None` when a device run would lose a glyph: its caller
    /// then stretches the run drawn at the font's size, which has its own limits.
    fn glyph_pictures(
        &mut self,
        glyphs: Vec<ShapedGlyph>,
        baseline: f32,
        [shape, unscaled]: [Shape; 2],
        device: Option<Device>,
    ) -> Option<Vec<JsValue>> {
        if glyphs.len() > MAX_TEXT_GLYPHS {
            return device.is_none().then(Vec::new);
        }
        let mut pictures = Vec::new();
        let mut bytes = 0usize;
        for glyph in glyphs {
            let x = f64::from(glyph.x);
            let y = f64::from(glyph.baseline - baseline);
            let ([x, y], phase) = device.map_or(([x, y], [0, 0]), |device| device.place(x, y));
            let Some(image) = self.raster(&glyph.font, glyph.glyph_id, Shape { phase, ..shape })
            else {
                // Some glyphs, such as a space, have no picture at any size.
                if device.is_some() && self.raster(&glyph.font, glyph.glyph_id, unscaled).is_some()
                {
                    return None;
                }
                continue;
            };
            let Some(data) = glyph_pixels(&image) else {
                continue;
            };
            bytes = bytes.saturating_add(data.len());
            if bytes > MAX_TEXT_RASTER_BYTES {
                if device.is_some() {
                    return None;
                }
                break;
            }
            pictures.push(JsValue::Array(vec![
                JsValue::from(x + f64::from(image.placement.left)),
                JsValue::from(y - f64::from(image.placement.top)),
                JsValue::from(image.placement.width),
                JsValue::from(image.placement.height),
                JsValue::from(image.content == Content::Color),
                JsValue::Bytes(data),
            ]));
        }
        Some(pictures)
    }
}

/// The number of pixels of a glyph's picture, or `None` when it shows nothing or is too large.
fn picture_size(width: u32, height: u32) -> Option<usize> {
    // Whitespace can have a shaped advance but no rasterized ink.
    // Do not turn its placement origin into a text bounding box.
    if width == 0 || height == 0 {
        return None;
    }
    let pixels = usize::try_from(u64::from(width) * u64::from(height)).ok()?;
    (width <= crate::limits::MAX_GLYPH_RASTER_DIMENSION
        && height <= crate::limits::MAX_GLYPH_RASTER_DIMENSION
        && pixels <= crate::limits::MAX_GLYPH_RASTER_PIXELS as usize)
        .then_some(pixels)
}

/// The coverage or colour bytes of a glyph's picture.
fn glyph_pixels(image: &Image) -> Option<Vec<u8>> {
    let pixels = picture_size(image.placement.width, image.placement.height)?;
    match image.content {
        Content::Mask if image.data.len() == pixels => Some(image.data.clone()),
        Content::Color if image.data.len() == pixels * 4 => Some(image.data.clone()),
        Content::SubpixelMask if image.data.len() == pixels * 3 => Some(
            image
                .data
                .chunks_exact(3)
                .map(|rgb| rgb.iter().copied().max().unwrap_or(0))
                .collect(),
        ),
        _ => None,
    }
}

fn font_spec(value: Option<&JsValue>) -> Option<FontSpec> {
    let JsValue::Array(parts) = value? else {
        return None;
    };
    if !matches!(parts.len(), 4 | 6) {
        return None;
    }
    let size = parts[1].as_number()?;
    let weight = parts[2].as_number()?;
    if !size.is_finite()
        || !(1.0..=768.0).contains(&size)
        || !weight.is_finite()
        || !(1.0..=1000.0).contains(&weight)
    {
        return None;
    }
    let family = parts[0].string_value();
    if family.len() > 1024 {
        return None;
    }
    let spacing = |index| -> Option<f32> {
        let value = parts.get(index).map_or(Some(0.0), JsValue::as_number)?;
        (value.is_finite() && value.abs() <= 1_000_000.0).then_some(value as f32)
    };
    Some(FontSpec {
        family: family.into(),
        size: size as f32,
        weight: weight as u16,
        italic: parts[3].as_boolean()?,
        underline: false,
        letter_spacing: spacing(4)?,
        word_spacing: spacing(5)?,
        rtl: false,
        kerning: true,
        variants: Default::default(),
        features: Default::default(),
    })
}

pub(super) fn dispatch(operation: &str, args: &[JsValue]) -> JsResult<Option<JsValue>> {
    dispatch_with(operation, args, |text, spec, stroke, options, device| {
        FONTS.with_borrow_mut(|fonts| fonts.run(text, spec, stroke, options, device))
    })
}

pub(in crate::engine::script) fn dispatch_owned(
    operation: &str,
    args: &[JsValue],
    owned: &mut Option<CanvasTextFonts>,
    web_fonts: &[crate::engine::WebFont],
) -> JsResult<Option<JsValue>> {
    dispatch_with(operation, args, |text, spec, stroke, options, device| {
        let fonts = owned.get_or_insert_with(CanvasTextFonts::new);
        if fonts.catalog.register_web_fonts(web_fonts) {
            fonts.shaper.clear();
            fonts.font_keys.clear();
            fonts.glyph_cache.clear();
            fonts.run_cache.clear();
            fonts.scale = ScaleContext::new();
        }
        fonts.run(text, spec, stroke, options, device)
    })
}

fn dispatch_with(
    operation: &str,
    args: &[JsValue],
    run: impl FnOnce(&str, &FontSpec, Option<f32>, &ShapeOptions, Option<Device>) -> JsValue,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "canvasParseSpacing" => parse_spacing(args),
        "canvasParseFont" => parse_font(args),
        "canvasMeasureText" | "canvasRasterText" | "canvasStrokeText" | "canvasDeviceText" => {
            run_text(operation, args, run)?
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}

fn parse_spacing(args: &[JsValue]) -> JsValue {
    let value = args.get(1).map(JsValue::string_value).unwrap_or_default();
    crate::engine::css::font_family::spacing::parse(&value)
        .map(|(serialized, terms)| {
            JsValue::Array(vec![
                JsValue::from(serialized),
                JsValue::Array(
                    terms
                        .into_iter()
                        .map(|term| JsValue::from(f64::from(term)))
                        .collect(),
                ),
            ])
        })
        .unwrap_or(JsValue::Null)
}

fn parse_font(args: &[JsValue]) -> JsValue {
    let value = args.get(1).map(JsValue::string_value).unwrap_or_default();
    crate::engine::css::font_family::parse_canvas_font(&value)
        .map(|spec| {
            JsValue::Array(vec![
                JsValue::from(spec.family.to_string()),
                JsValue::from(f64::from(spec.size)),
                JsValue::from(f64::from(spec.weight)),
                JsValue::from(spec.italic),
            ])
        })
        .unwrap_or(JsValue::Null)
}

fn run_text(
    operation: &str,
    args: &[JsValue],
    run: impl FnOnce(&str, &FontSpec, Option<f32>, &ShapeOptions, Option<Device>) -> JsValue,
) -> JsResult<JsValue> {
    let text = args.get(1).map(JsValue::string_value).unwrap_or_default();
    if text.len() > MAX_TEXT_BYTES {
        return Err(JsNativeError::range()
            .with_message("Canvas text exceeds the text budget")
            .into());
    }
    let spec = font_spec(args.get(2))
        .ok_or_else(|| JsNativeError::typ().with_message("Canvas text requires a valid font"))?;
    let on_device = operation == "canvasDeviceText";
    let strokes = on_device && !matches!(args.get(3), None | Some(JsValue::Null));
    let stroke_width = if operation == "canvasStrokeText" || strokes {
        let width = args.get(3).and_then(JsValue::as_number).unwrap_or(1.0);
        Some(width.clamp(0.01, 128.0) as f32)
    } else {
        None
    };
    let options = shaping_options(args.get(4)).ok_or_else(|| {
        JsNativeError::typ().with_message("Canvas text requires valid shaping options")
    })?;
    let device = if on_device {
        Some(device(args.get(5)).ok_or_else(|| {
            JsNativeError::typ().with_message("Canvas text requires a usable transform")
        })?)
    } else {
        None
    };
    Ok(run(&text, &spec, stroke_width, &options, device))
}

fn device(value: Option<&JsValue>) -> Option<Device> {
    let JsValue::Array(parts) = value? else {
        return None;
    };
    let values = parts
        .iter()
        .map(JsValue::as_number)
        .collect::<Option<Vec<_>>>()?;
    Device::new(values.try_into().ok()?)
}

fn shaping_options(value: Option<&JsValue>) -> Option<ShapeOptions> {
    let Some(value) = value else {
        return Some(ShapeOptions::default());
    };
    let JsValue::Array(parts) = value else {
        return None;
    };
    if parts.len() != 3 {
        return None;
    }
    let JsValue::String(direction) = &parts[0] else {
        return None;
    };
    let rtl = match direction.as_str() {
        "ltr" => false,
        "rtl" => true,
        _ => return None,
    };
    let JsValue::String(language) = &parts[1] else {
        return None;
    };
    if language.len() > 256 {
        return None;
    }
    let JsValue::String(kerning) = &parts[2] else {
        return None;
    };
    let kerning = match kerning.as_str() {
        "auto" | "normal" => true,
        "none" => false,
        _ => return None,
    };
    Some(ShapeOptions {
        rtl: Some(rtl),
        language: language.parse().ok(),
        kerning,
    })
}
