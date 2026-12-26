//! CSS Transforms 1 §9.1 requires commas between translate/matrix arguments.
//! Tokenized groups preserve nested math, escapes and comments. Invalid second
//! coordinates must invalidate the whole declaration, not silently become zero.
//!
//! The 3D functions that keep a box parallel to the page are its 2D ones with a depth. Nothing
//! here projects a depth, which only `perspective` would show, so it is checked and dropped.
//! Functions that turn a box out of the page stay invalid.
//! https://drafts.csswg.org/css-transforms-2/#three-d-transform-functions
use super::*;
use crate::engine::css::{
    syntax::{borrowed_components, function},
    value_parser::numbers,
};

pub(in crate::engine::css) fn parse_transform(value: &str) -> Option<TransformList> {
    let value = value.trim();
    if value.len() > 16_384 {
        return None;
    }
    if value.eq_ignore_ascii_case("none") {
        return Some(TransformList::default());
    }
    let functions = borrowed_components(value)?;
    if functions.is_empty() || functions.len() > 64 {
        return None;
    }
    let mut operations = Vec::with_capacity(functions.len());
    for component in functions {
        operations.push(operation(component)?);
    }
    Some(TransformList(operations))
}

fn operation(source: &str) -> Option<Operation> {
    let (name, body) = function(source)?;
    let arguments = borrowed_components(body)?;
    let arguments = arguments.as_slice();
    match name.to_ascii_lowercase().as_str() {
        name @ ("translate" | "translatex" | "translatey" | "translate3d" | "translatez") => {
            translation(name, arguments).map(Operation::Translate)
        }
        name @ ("scale" | "scalex" | "scaley" | "scale3d" | "scalez") => {
            factors(name, arguments).map(Operation::Scale)
        }
        "rotate" | "rotatez" => match arguments {
            [value] => angle(value).map(Operation::Rotate),
            _ => None,
        },
        name @ ("skew" | "skewx" | "skewy") => angles(name, arguments).map(Operation::Skew),
        "matrix" => matrix(arguments),
        _ => None,
    }
}

pub(super) fn both<T>(x: Option<T>, y: Option<T>) -> Option<[T; 2]> {
    Some([x?, y?])
}

fn translation(name: &str, arguments: &[&str]) -> Option<TranslateOperation> {
    let zero = Some(Length::Px(0.0));
    let [x, y] = match (name, arguments) {
        ("translate" | "translatex", [x]) => both(length(x), zero),
        ("translate", [x, ",", y]) => both(length(x), length(y)),
        ("translatey", [y]) => both(zero, length(y)),
        ("translate3d", [x, ",", y, ",", z]) => {
            depth(z)?;
            both(length(x), length(y))
        }
        ("translatez", [z]) => {
            depth(z)?;
            both(zero.clone(), zero)
        }
        _ => None,
    }?;
    Some(TranslateOperation { x, y })
}

fn factors(name: &str, arguments: &[&str]) -> Option<[f32; 2]> {
    match (name, arguments) {
        ("scale", [value]) => scale(value).map(|value| [value, value]),
        ("scale", [x, ",", y]) => both(scale(x), scale(y)),
        ("scalex", [x]) => both(scale(x), Some(1.0)),
        ("scaley", [y]) => both(Some(1.0), scale(y)),
        ("scale3d", [x, ",", y, ",", z]) => {
            scale(z)?;
            both(scale(x), scale(y))
        }
        ("scalez", [z]) => scale(z).map(|_| [1.0, 1.0]),
        _ => None,
    }
}

fn angles(name: &str, arguments: &[&str]) -> Option<[f32; 2]> {
    match (name, arguments) {
        ("skew" | "skewx", [x]) => both(angle(x), Some(0.0)),
        ("skew", [x, ",", y]) => both(angle(x), angle(y)),
        ("skewy", [y]) => both(Some(0.0), angle(y)),
        _ => None,
    }
}

fn matrix(arguments: &[&str]) -> Option<Operation> {
    let [a, ",", b, ",", c, ",", d, ",", x, ",", y] = arguments else {
        return None;
    };
    let [Some(a), Some(b), Some(c), Some(d), Some(x), Some(y)] =
        [*a, *b, *c, *d, *x, *y].map(numbers::number)
    else {
        return None;
    };
    // Keep identity-linear matrices as translations so percentages in
    // interpolation stay deferred rather than taking a matrix fallback.
    Some(if [a, b, c, d] == [1.0, 0.0, 0.0, 1.0] {
        Operation::Translate(TranslateOperation {
            x: Length::Px(x),
            y: Length::Px(y),
        })
    } else {
        Operation::Matrix(crate::engine::affine::Affine2D(
            [a, b, c, d, x, y].map(f64::from),
        ))
    })
}

fn length(value: &str) -> Option<Length> {
    let length = parse_length(value)?;
    (!matches!(length, Length::Auto)).then_some(length)
}

/// Checks a depth, which has no reference box and so no percentages.
fn depth(value: &str) -> Option<()> {
    let depth = length(value)?;
    let at = |basis| depth.resolve(basis, 16.0);
    (at(0.0) == at(1000.0)).then_some(())
}

pub(super) fn scale(value: &str) -> Option<f32> {
    numbers::number(value).or_else(|| numbers::percentage(value).map(|v| v / 100.0))
}

pub(super) fn angle(value: &str) -> Option<f32> {
    // Unitless zero is valid in transform functions, but not other numbers.
    super::super::value_parser::math::radians(value)
        .or_else(|| (numbers::number(value) == Some(0.0)).then_some(0.0))
}

#[cfg(test)]
mod tests;
