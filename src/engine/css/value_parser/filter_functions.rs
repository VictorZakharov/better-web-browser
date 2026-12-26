//! Filter Effects function admission shared by CSS-value consumers, using the tokenizer,
//! typed math, length and color parsers rather than a second regexp grammar.
//! https://drafts.csswg.org/filter-effects-1/#filter-functions
use super::*;

pub(crate) mod color;

const MAX_SOURCE: usize = 16_384;
const MAX_FUNCTIONS: usize = 64;

#[derive(Clone, Copy)]
pub(crate) struct Environment {
    pub font_size: f32,
    pub root_font_size: f32,
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub current_color: Color,
}

impl Default for Environment {
    fn default() -> Self {
        Self {
            font_size: 10.0,
            root_font_size: 16.0,
            viewport_width: 300.0,
            viewport_height: 150.0,
            current_color: Color::BLACK,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Operation {
    pub name: &'static str,
    pub value: Argument,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Argument {
    Scalar(f32),
    Shadow {
        x: f32,
        y: f32,
        blur: f32,
        channels: [u8; 4],
        origin_clean: bool,
    },
}

/// The function names that this subset admits.
const NAMES: [&str; 10] = [
    "blur",
    "brightness",
    "contrast",
    "drop-shadow",
    "grayscale",
    "hue-rotate",
    "invert",
    "opacity",
    "saturate",
    "sepia",
];

pub(crate) fn parse(source: &str, environment: Environment) -> Option<Vec<Operation>> {
    if source.len() > MAX_SOURCE || source.trim().is_empty() {
        return None;
    }
    if syntax::ident(source).as_deref() == Some("none") {
        return Some(Vec::new());
    }
    let parts = syntax::borrowed_components(source)?;
    if parts.is_empty() || parts.len() > MAX_FUNCTIONS {
        return None;
    }
    parts
        .into_iter()
        .map(|part| operation(part, environment))
        .collect()
}

fn operation(source: &str, environment: Environment) -> Option<Operation> {
    let (name, argument) = syntax::function(source)?;
    let argument = if syntax::borrowed_components(argument)?.is_empty() {
        ""
    } else {
        argument
    };
    let name = NAMES.into_iter().find(|known| *known == name)?;
    let value = match name {
        "drop-shadow" => shadow(argument, environment),
        "blur" if argument.trim().is_empty() => Some(Argument::Scalar(0.0)),
        "blur" => nonnegative_length(argument, environment).map(Argument::Scalar),
        "hue-rotate" => hue_angle(argument).map(Argument::Scalar),
        _ => factor(argument, name).map(Argument::Scalar),
    }?;
    Some(Operation { name, value })
}

fn hue_angle(source: &str) -> Option<f32> {
    if source.trim().is_empty()
        || (syntax::function(source).is_none()
            && value_parser::numbers::number(source) == Some(0.0))
    {
        Some(0.0)
    } else {
        value_parser::math::radians(source)
    }
}

fn factor(source: &str, name: &str) -> Option<f32> {
    let source = source.trim();
    let amount = if source.is_empty() {
        1.0
    } else {
        value_parser::numbers::number(source)
            .or_else(|| value_parser::numbers::percentage(source).map(|value| value / 100.0))?
    };
    let amount = nonnegative(source, amount)?;
    Some(
        if matches!(name, "grayscale" | "invert" | "opacity" | "sepia") {
            amount.min(1.0)
        } else {
            amount
        },
    )
}

fn length(source: &str, environment: Environment) -> Option<f32> {
    let value = parse_length(source)?;
    // Percentage cancellation still carries percentage type in the typed math
    // parser. Filter blur/offset grammar is <length>, never <length-percentage>.
    if value.has_percentage() || matches!(value, Length::Auto) {
        return None;
    }
    let value = value
        .resolve_root_font_units(environment.root_font_size)
        .resolve_viewport_units(environment.viewport_width, environment.viewport_height)
        .resolve(0.0, environment.font_size)?;
    value.is_finite().then_some(value)
}

fn nonnegative(source: &str, value: f32) -> Option<f32> {
    if !value.is_finite() {
        return None;
    }
    // CSS Values 4 range checking clamps a calculation's computed result;
    // negative literal values instead invalidate the declaration.
    if syntax::function(source).is_some() {
        Some(value.max(0.0))
    } else {
        (value >= 0.0).then_some(value)
    }
}

fn nonnegative_length(source: &str, environment: Environment) -> Option<f32> {
    nonnegative(source, length(source, environment)?)
}

fn shadow(source: &str, environment: Environment) -> Option<Argument> {
    let parts = syntax::borrowed_components(source)?;
    if !(2..=4).contains(&parts.len()) {
        return None;
    }
    let (color, lengths) = split_color(&parts, environment);
    let (channels, origin_clean) = shadow_color(color, environment)?;
    let (x, y, blur) = match lengths {
        [x, y] => (x, y, 0.0),
        [x, y, blur] => (x, y, nonnegative_length(blur, environment)?),
        _ => return None,
    };
    Some(Argument::Shadow {
        x: length(x, environment)?,
        y: length(y, environment)?,
        blur,
        channels,
        origin_clean,
    })
}

/// The color before or after the lengths of a shadow, and the other components.
fn split_color<'a, 'b>(parts: &'b [&'a str], environment: Environment) -> (&'a str, &'b [&'a str]) {
    let is_length = |part: &str| length(part, environment).is_some();
    match parts {
        [color, lengths @ ..] if !is_length(color) => (*color, lengths),
        [lengths @ .., color] if !is_length(color) => (*color, lengths),
        lengths => ("currentcolor", lengths),
    }
}

/// The channels of a color, and whether they do not reveal the element's own color.
fn shadow_color(source: &str, environment: Environment) -> Option<([u8; 4], bool)> {
    let origin_clean = syntax::ident(source).as_deref() != Some("currentcolor");
    let color = if origin_clean {
        parse_color(source)?
    } else {
        environment.current_color
    };
    Some((
        [color.red, color.green, color.blue, color.alpha],
        origin_clean,
    ))
}

#[cfg(test)]
mod tests;
