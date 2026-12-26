//! CSSOM font shorthand expansion/serialization preserves specified values.
//! Reset-only components must also have initial values for shorthand emission.
use super::*;

pub(crate) const LONGHANDS: [&str; 10] = [
    "font-style",
    "font-weight",
    "font-size",
    "line-height",
    "font-family",
    "font-feature-settings",
    "font-kerning",
    "font-variant-ligatures",
    "font-variant-numeric",
    "font-variant-caps",
];

pub(super) fn expand(value: &str) -> Option<Vec<(String, String)>> {
    if variables::contains_valid_variable_reference(value) {
        return None;
    }
    let values = if css_wide::supports_css_wide_keyword("font", value) {
        vec![value.to_ascii_lowercase(); LONGHANDS.len()]
    } else {
        let parsed = super::super::super::shorthands::font::parse(value)?;
        vec![
            parsed.style,
            parsed.weight.to_string(),
            parsed.size,
            parsed.line_height,
            parsed.family,
            "normal".into(),
            "auto".into(),
            "normal".into(),
            "normal".into(),
            if parsed.small_caps {
                "small-caps"
            } else {
                "normal"
            }
            .into(),
        ]
    };
    Some(
        LONGHANDS
            .into_iter()
            .map(str::to_owned)
            .zip(values)
            .collect(),
    )
}

/// Whether the longhands that the shorthand cannot set have the values it resets them to.
fn fits_shorthand(values: &[String]) -> bool {
    let has_wide_keyword = values
        .iter()
        .any(|value| css_wide::supports_css_wide_keyword("font", value));
    !has_wide_keyword
        && [&values[5], &values[6], &values[7], &values[8]]
            == ["normal", "auto", "normal", "normal"]
        && matches!(values[9].as_str(), "normal" | "small-caps")
}

pub(crate) fn serialize(values: &[String]) -> String {
    if values.len() != LONGHANDS.len() || values.iter().any(String::is_empty) {
        return String::new();
    }
    if values.iter().all(|value| value == &values[0])
        && css_wide::supports_css_wide_keyword("font", &values[0])
    {
        return values[0].clone();
    }
    if !fits_shorthand(values) {
        return String::new();
    }
    let mut parts = Vec::new();
    if values[0] != "normal" {
        parts.push(values[0].clone());
    }
    if values[9] == "small-caps" {
        parts.push(values[9].clone());
    }
    if !matches!(values[1].as_str(), "normal" | "400") {
        parts.push(values[1].clone());
    }
    parts.push(values[2].clone());
    if values[3] != "normal" {
        parts.push(format!("/ {}", values[3]));
    }
    parts.push(values[4].clone());
    let value = parts.join(" ");
    if super::super::super::shorthands::font::parse(&value).is_some() {
        value
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests;
