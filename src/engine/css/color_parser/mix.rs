//! CSS Color 5 color-mix() with premultiplied-alpha interpolation.
//! Unsupported interpolation methods are invalid declarations, never guessed.

mod coordinates;
mod cylindrical;

use super::{ResolvedColor, finite, parse_color_depth};

#[derive(Clone, Copy)]
enum Space {
    Srgb,
    SrgbLinear,
    Oklab,
    XyzD65,
    XyzD50,
    Lab,
    DisplayP3,
    DisplayP3Linear,
    A98,
    ProPhoto,
    Rec2020,
    Hsl,
    Hwb,
    Lch,
    Oklch,
}

#[derive(Clone, Copy)]
enum HueMethod {
    Shorter,
    Longer,
    Increasing,
    Decreasing,
}

impl Space {
    fn is_cylindrical(self) -> bool {
        matches!(self, Self::Hsl | Self::Hwb | Self::Lch | Self::Oklch)
    }

    fn named(name: &str) -> Option<Self> {
        const NAMES: [(&str, Space); 16] = [
            ("srgb", Space::Srgb),
            ("srgb-linear", Space::SrgbLinear),
            ("oklab", Space::Oklab),
            ("xyz", Space::XyzD65),
            ("xyz-d65", Space::XyzD65),
            ("xyz-d50", Space::XyzD50),
            ("lab", Space::Lab),
            ("display-p3", Space::DisplayP3),
            ("display-p3-linear", Space::DisplayP3Linear),
            ("a98-rgb", Space::A98),
            ("prophoto-rgb", Space::ProPhoto),
            ("rec2020", Space::Rec2020),
            ("hsl", Space::Hsl),
            ("hwb", Space::Hwb),
            ("lch", Space::Lch),
            ("oklch", Space::Oklch),
        ];
        let mut names = NAMES.iter();
        names.find(|(known, _)| *known == name).map(|entry| entry.1)
    }
}

impl HueMethod {
    fn named(name: &str) -> Option<Self> {
        match name {
            "shorter" => Some(Self::Shorter),
            "longer" => Some(Self::Longer),
            "increasing" => Some(Self::Increasing),
            "decreasing" => Some(Self::Decreasing),
            _ => None,
        }
    }
}

struct Item {
    color: ResolvedColor,
    weight: Option<f64>,
}

pub(super) fn parse(body: &str, depth: usize) -> Option<ResolvedColor> {
    let parts = split_top_level(body)?;
    let first = parts.first()?.trim().to_ascii_lowercase();
    let ((space, hue_method), items) = if let Some(method) = first.strip_prefix("in ") {
        (interpolation_method(method)?, &parts[1..])
    } else {
        ((Space::Oklab, HueMethod::Shorter), &parts[..])
    };
    if items.is_empty() {
        return None;
    }
    let mut items = items
        .iter()
        .map(|item| parse_item(item, depth))
        .collect::<Option<Vec<_>>>()?;
    distribute_omitted_weights(&mut items);
    let total = items
        .iter()
        .map(|item| item.weight.unwrap_or(0.0))
        .sum::<f64>();
    let alpha_multiplier = total.min(1.0);
    let divisor = if total == 0.0 {
        items.len() as f64
    } else {
        total
    };
    let mix = if space.is_cylindrical() {
        cylindrical::mix(space, hue_method, &items, total, divisor)
    } else {
        rectangular_mix(space, &items, total, divisor)
    };
    Some(ResolvedColor {
        alpha: mix.alpha * alpha_multiplier,
        ..mix
    })
}

/// The color space and hue method after `in`, in lower case.
fn interpolation_method(source: &str) -> Option<(Space, HueMethod)> {
    let tokens = source.split_ascii_whitespace().collect::<Vec<_>>();
    let space = Space::named(tokens.first()?)?;
    let hue_method = match tokens.as_slice() {
        [_] => HueMethod::Shorter,
        [_, method, "hue"] if space.is_cylindrical() => HueMethod::named(method)?,
        _ => return None,
    };
    Some((space, hue_method))
}

/// Items without a percentage share what the others leave of 100%.
fn distribute_omitted_weights(items: &mut [Item]) {
    let specified = items.iter().filter_map(|item| item.weight).sum::<f64>();
    let omitted = items.iter().filter(|item| item.weight.is_none()).count();
    let omitted_weight = if omitted > 0 {
        (1.0 - specified).max(0.0) / omitted as f64
    } else {
        0.0
    };
    for item in items {
        item.weight.get_or_insert(omitted_weight);
    }
}

fn normalized_weight(item: &Item, total: f64, divisor: f64) -> f64 {
    if total == 0.0 {
        1.0 / divisor
    } else {
        item.weight.unwrap_or(0.0) / divisor
    }
}

fn rectangular_mix(space: Space, items: &[Item], total: f64, divisor: f64) -> ResolvedColor {
    let mut alpha = 0.0;
    let mut channels = [0.0; 3];
    for item in items {
        let contribution = normalized_weight(item, total, divisor) * item.color.alpha;
        alpha += contribution;
        let coordinates = coordinates::from_srgb(space, item.color.rgb);
        for index in 0..3 {
            channels[index] += coordinates[index] * contribution;
        }
    }
    if alpha > 0.0 {
        channels = channels.map(|channel| channel / alpha);
    }
    ResolvedColor {
        rgb: coordinates::to_srgb(space, channels),
        alpha,
    }
}

fn parse_item(input: &str, depth: usize) -> Option<Item> {
    let input = input.trim();
    if let Some((percent, rest)) = input.split_once(char::is_whitespace)
        && percent.ends_with('%')
    {
        return Some(Item {
            color: parse_color_depth(rest.trim(), depth)?,
            weight: Some(weight(percent)?),
        });
    }
    if let Some(gap) = input.rfind(char::is_whitespace) {
        let (color, percent) = input.split_at(gap);
        if percent.trim().ends_with('%') {
            return Some(Item {
                color: parse_color_depth(color.trim(), depth)?,
                weight: Some(weight(percent.trim())?),
            });
        }
    }
    Some(Item {
        color: parse_color_depth(input, depth)?,
        weight: None,
    })
}

fn weight(value: &str) -> Option<f64> {
    let percent = finite(value.strip_suffix('%')?)?;
    (0.0..=100.0).contains(&percent).then_some(percent / 100.0)
}

fn split_top_level(value: &str) -> Option<Vec<&str>> {
    let mut parts = Vec::new();
    let mut level = 0usize;
    let mut start = 0usize;
    for (index, character) in value.char_indices() {
        level = nested_level(level, character)?;
        if character == ',' && level == 0 {
            parts.push(non_empty(&value[start..index])?);
            start = index + 1;
        }
    }
    parts.push(non_empty(&value[start..])?);
    (level == 0).then_some(parts)
}

fn nested_level(level: usize, character: char) -> Option<usize> {
    let level = match character {
        '(' => level + 1,
        ')' => level.checked_sub(1)?,
        _ => level,
    };
    (level <= 8).then_some(level)
}

fn non_empty(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}
