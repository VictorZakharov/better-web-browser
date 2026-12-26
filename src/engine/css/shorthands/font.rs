//! Parse supported font shorthand components before mutating any longhand.
//! https://drafts.csswg.org/css-fonts-4/#font-prop
use super::*;

pub(in crate::engine::css) struct FontShorthand {
    pub size: String,
    pub line_height: String,
    pub family: String,
    pub weight: u16,
    pub style: String,
    pub small_caps: bool,
}

/// The `font-variant-caps` values with synthesis: `small-caps` lowercase letters render as
/// reduced-size capitals. Other caps values are declined until they are rendered.
/// https://drafts.csswg.org/css-fonts-4/#font-variant-caps-prop
pub(in crate::engine::css) fn font_caps(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "normal" => Some(false),
        "small-caps" => Some(true),
        _ => None,
    }
}

pub(in crate::engine::css) fn parse(value: &str) -> Option<FontShorthand> {
    let parts = components(value)?;
    let index = parts.iter().position(|part| {
        // A nonzero bare number before the size is a font weight, not a length.
        if part.parse::<f32>().is_ok_and(|number| number != 0.0) {
            return false;
        }
        parse_font_size(part, 16.0).is_some()
    })?;
    let mut family_start = index + 1;
    let line_height = if parts.get(family_start).is_some_and(|part| part == "/") {
        let line = parts.get(family_start + 1)?;
        LineHeight::parse(line)?;
        family_start += 2;
        line.clone()
    } else {
        "normal".into()
    };
    let family = font_family::specified(&parts[family_start..].join(" "))?;
    let face = Face::parse(&parts[..index])?;
    Some(FontShorthand {
        size: parts[index].clone(),
        line_height,
        family,
        weight: face.weight.unwrap_or(400),
        style: face.style.unwrap_or_else(|| "normal".into()),
        small_caps: face.small_caps,
    })
}

/// The components before the size.
#[derive(Default)]
struct Face {
    weight: Option<u16>,
    style: Option<String>,
    small_caps: bool,
}

impl Face {
    fn parse(parts: &[String]) -> Option<Self> {
        let mut face = Self::default();
        for part in parts {
            let part = part.to_ascii_lowercase();
            if part == "normal" {
                continue;
            }
            // The shorthand's variant slot accepts only `normal` or `small-caps`.
            if !face.small_caps && part == "small-caps" {
                face.small_caps = true;
            } else if face.style.is_none() && matches!(part.as_str(), "italic" | "oblique") {
                face.style = Some(part);
            } else if face.weight.is_none() {
                face.weight = Some(weight(&part)?);
            } else {
                return None;
            }
        }
        // Supported style/weight plus normal variant/width slots are unordered.
        // Non-normal width and system fonts are declined until selection works.
        (parts.len() <= 4).then_some(face)
    }
}

fn weight(value: &str) -> Option<u16> {
    if value == "bold" {
        return Some(700);
    }
    let number = value.parse::<u16>().ok()?;
    (1..=1000).contains(&number).then_some(number)
}

pub(in crate::engine::css) fn apply_font_shorthand(
    style: &mut ComputedStyle,
    value: &str,
    inherited_size: f32,
    width: f32,
    height: f32,
) {
    let Some(parts) = parse(value) else {
        return;
    };
    let Some(size) = parse_font_size_for_viewport(
        &parts.size,
        inherited_size,
        width,
        height,
        style.root_font_size,
    ) else {
        return;
    };
    style.font_size = size;
    style.line_height_value = LineHeight::parse(&parts.line_height).unwrap();
    style.font_family = parts.family.into();
    style.font_weight = parts.weight;
    style.italic = parts.style != "normal";
    style.font_features = FontFeatures::default();
    style.font_kerning = FontKerning::Auto;
    style.font_ligatures = FontLigatures::default();
    style.font_numeric = FontNumeric::default();
    style.font_small_caps = parts.small_caps;
}

#[cfg(test)]
mod tests;
