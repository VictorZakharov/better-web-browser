use crate::limits::{MAX_FONT_BYTES, MAX_FONT_TABLES};

#[derive(Debug, Clone, PartialEq)]
pub struct WebFontFace {
    pub family: String,
    pub weight: u16,
    /// Inclusive CSS Fonts 4 descriptor interval; matching uses this instead of `weight`.
    pub weight_min: f32,
    pub weight_max: f32,
    pub italic: bool,
    pub url: String,
    /// Supported remote candidates after `url`, in authored order.
    pub fallback_urls: Vec<String>,
    pub unicode_range: String,
    pub features: crate::engine::css::FontFeatures,
}

pub(crate) mod descriptors;
mod face_match;
pub(crate) mod loading_identity;
#[cfg(windows)]
pub(crate) mod shaping;
pub(crate) mod sources;
#[cfg(all(test, windows))]
pub(crate) mod test_features;
#[cfg(test)]
mod tests;
pub(crate) mod unicode_ranges;
mod validation;
mod woff;
#[cfg(test)]
use woff::align4;
use woff::decode_woff;

#[derive(Debug, Clone)]
pub struct WebFont {
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    /// Validated immutable font bytes shared by page snapshots and font catalogs.
    pub sfnt: std::sync::Arc<[u8]>,
    pub source_url: String,
    /// Script-owned FontFaceSet membership; stylesheet faces have no source ID.
    pub script_source_id: Option<u32>,
    pub(crate) unicode_ranges: unicode_ranges::UnicodeRanges,
    pub features: crate::engine::css::FontFeatures,
}

#[cfg(test)]
fn discover_font_faces(css: &str, stylesheet_url: &str) -> Vec<WebFontFace> {
    crate::engine::css::stylesheet::font_faces::collect(
        css,
        stylesheet_url,
        crate::engine::css::media::MediaEnvironment::new(800.0, 600.0, 1.0, false),
    )
}

pub fn decode_web_font(face: &WebFontFace, bytes: &[u8]) -> Result<WebFont, String> {
    if bytes.len() > MAX_FONT_BYTES {
        return Err(format!(
            "webfont source exceeds the {MAX_FONT_BYTES}-byte limit"
        ));
    }
    let sfnt = match bytes.get(..4) {
        Some(b"wOFF") => decode_woff(bytes)?,
        Some(b"wOF2") => decode_woff2(bytes)?,
        Some(b"OTTO") | Some([0, 1, 0, 0]) | Some(b"true") | Some(b"typ1") => bytes.to_vec(),
        _ => return Err("unsupported webfont container".into()),
    };
    if sfnt.len() > MAX_FONT_BYTES {
        return Err(format!(
            "decoded webfont exceeds the {MAX_FONT_BYTES}-byte limit"
        ));
    }
    validation::validate(&sfnt)?;
    Ok(WebFont {
        family: face.family.clone(),
        weight: face.weight,
        italic: face.italic,
        sfnt: sfnt.into(),
        source_url: face.url.clone(),
        script_source_id: None,
        unicode_ranges: unicode_ranges::UnicodeRanges::parse(&face.unicode_range)
            .ok_or_else(|| "invalid font unicode-range descriptor".to_owned())?,
        features: face.features.clone(),
    })
}

fn decode_woff2(bytes: &[u8]) -> Result<Vec<u8>, String> {
    // Reject oversized containers before the decoder allocates reconstructed tables.
    if bytes.len() < 48
        || read_u32(bytes, 16)? as usize > MAX_FONT_BYTES
        || read_u16(bytes, 12)? as usize > MAX_FONT_TABLES
    {
        return Err("WOFF2 font exceeds the browser font limits".into());
    }
    wuff::decompress_woff2(bytes).map_err(|error| format!("invalid WOFF2 font: {error}"))
}

#[cfg(test)]
fn parse_font_weight(value: &str) -> Option<(f32, f32)> {
    descriptors::weight(value)
}

fn read_u16(bytes: &[u8], offset: usize) -> Result<u16, String> {
    bytes
        .get(offset..offset + 2)
        .and_then(|value| value.try_into().ok())
        .map(u16::from_be_bytes)
        .ok_or_else(|| "truncated font data".into())
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, String> {
    bytes
        .get(offset..offset + 4)
        .and_then(|value| value.try_into().ok())
        .map(u32::from_be_bytes)
        .ok_or_else(|| "truncated font data".into())
}

fn write_u16(bytes: &mut [u8], offset: usize, value: u16) -> Result<(), String> {
    bytes
        .get_mut(offset..offset + 2)
        .ok_or_else(|| "truncated font output".to_string())?
        .copy_from_slice(&value.to_be_bytes());
    Ok(())
}

fn write_u32(bytes: &mut [u8], offset: usize, value: u32) -> Result<(), String> {
    bytes
        .get_mut(offset..offset + 4)
        .ok_or_else(|| "truncated font output".to_string())?
        .copy_from_slice(&value.to_be_bytes());
    Ok(())
}
