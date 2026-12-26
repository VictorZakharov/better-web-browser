//! CSSOM serialization for values already computed by the cascade engine.

use super::*;

mod backgrounds;
pub(crate) mod declarations;
pub(super) mod lengths;
pub(super) use lengths::serialize_length;

const MAX_DIAGNOSTIC_CUSTOM_PROPERTIES: usize = 64;

pub(crate) fn diagnostic_custom_properties(style: &ComputedStyle) -> (u64, Vec<(String, String)>) {
    let mut names = style.custom_properties.keys().collect::<Vec<_>>();
    names.sort_unstable();
    let count = names.len() as u64;
    if names.len() > MAX_DIAGNOSTIC_CUSTOM_PROPERTIES {
        let edge = 24;
        let radius = names
            .iter()
            .filter(|name| name.contains("radius"))
            .take(16)
            .copied()
            .collect::<Vec<_>>();
        names = names[..edge]
            .iter()
            .chain(&radius)
            .chain(&names[names.len() - edge..])
            .copied()
            .collect();
        names.sort_unstable();
        names.dedup();
    }
    let values = names
        .into_iter()
        .filter_map(|name| resolved_property_value(style, name).map(|value| (name.clone(), value)))
        .collect();
    (count, values)
}

pub(crate) fn resolved_property_value(style: &ComputedStyle, name: &str) -> Option<String> {
    if name.starts_with("--") {
        let value = style.custom_properties.get(name)?;
        return super::variables::substitute_variables(value, &style.custom_properties);
    }
    properties::property(name)
        .and_then(|property| property.computed_text(style, name))
        .or_else(|| backgrounds::property(style, name))
}

pub(in crate::engine::css) fn serialize_color(color: Color) -> String {
    if color.alpha == u8::MAX {
        format!("rgb({}, {}, {})", color.red, color.green, color.blue)
    } else {
        format!(
            "rgba({}, {}, {}, {})",
            color.red,
            color.green,
            color.blue,
            serialize_number(f32::from(color.alpha) / 255.0)
        )
    }
}

pub(super) fn serialize_px(value: f32) -> String {
    format!("{}px", serialize_number(value))
}

// These computed properties are exposed to CSSOM View's scroll-into-view
// algorithm. Relative font/viewport units have already been normalized by
// the cascade; scroll-padding percentages retain their scrollport basis.
pub(super) fn serialize_scroll_spacing(value: Length, font_size: f32) -> String {
    match value {
        Length::Auto => "auto".to_string(),
        Length::Percent(percent) => format!("{}%", serialize_number(percent)),
        Length::Calc { percent, .. } if percent != 0.0 => {
            let px = value.resolve(0.0, font_size).unwrap_or(0.0);
            let sign = if percent < 0.0 { "-" } else { "+" };
            format!(
                "calc({}px {} {}%)",
                serialize_number(px),
                sign,
                serialize_number(percent.abs())
            )
        }
        _ => serialize_px(value.resolve(0.0, font_size).unwrap_or(0.0)),
    }
}

pub(super) fn serialize_scroll_edges(edges: Edges, font_size: f32) -> String {
    let top = serialize_scroll_spacing(edges.top, font_size);
    let right = serialize_scroll_spacing(edges.right, font_size);
    let bottom = serialize_scroll_spacing(edges.bottom, font_size);
    let left = serialize_scroll_spacing(edges.left, font_size);
    let mut parts = vec![top];
    if bottom != parts[0] || right != parts[0] || left != parts[0] {
        parts.push(right);
        if bottom != parts[0] || left != parts[1] {
            parts.push(bottom);
            if left != parts[1] {
                parts.push(left);
            }
        }
    }
    parts.join(" ")
}

pub(super) fn serialize_number(value: f32) -> String {
    if value == 0.0 {
        "0".to_string()
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests;
