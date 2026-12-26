//! CSS timing functions share typed math with lengths, times and colors.
//! Normalize arguments before handing them to the existing animation sampler;
//! accepting a string which the sampler cannot evaluate would fake support.
use crate::engine::css::{
    syntax::{borrowed_components, function, ident},
    value_parser::numbers,
};
#[cfg(test)]
mod tests;

pub(super) fn normalize(value: &str) -> Option<String> {
    if value.len() > 16_384 {
        return None;
    }
    let value = value.trim().to_ascii_lowercase();
    if let Some(name) = ident(&value)
        && matches!(
            name.as_str(),
            "linear" | "ease" | "ease-in" | "ease-out" | "ease-in-out" | "step-start" | "step-end"
        )
    {
        return Some(name);
    }
    let (name, body) = function(&value)?;
    let tokens = borrowed_components(body)?;
    match name.as_str() {
        "cubic-bezier" => cubic_bezier(&tokens),
        "steps" => steps(&tokens),
        "linear" => linear(&tokens),
        _ => None,
    }
}

fn cubic_bezier(tokens: &[&str]) -> Option<String> {
    let [a, ",", b, ",", c, ",", d] = tokens else {
        return None;
    };
    let points = [*a, *b, *c, *d].map(numbers::number);
    let [Some(a), Some(b), Some(c), Some(d)] = points else {
        return None;
    };
    if !(0.0..=1.0).contains(&a) || !(0.0..=1.0).contains(&c) {
        return None;
    }
    Some(format!("cubic-bezier({a}, {b}, {c}, {d})"))
}

fn steps(tokens: &[&str]) -> Option<String> {
    let (count, position) = match tokens {
        [count] => (*count, "end".to_owned()),
        [count, ",", position] => (*count, ident(position)?),
        _ => return None,
    };
    // Values 4 §10.12: calculated integers clamp to this argument's
    // positive range; literal zero/negative counts remain invalid.
    let count = numbers::positive_integer(count)?;
    if count < 1
        || position == "jump-none" && count < 2
        || !matches!(
            position.as_str(),
            "start" | "end" | "jump-start" | "jump-end" | "jump-none" | "jump-both"
        )
    {
        return None;
    }
    Some(format!("steps({count}, {position})"))
}

fn linear(tokens: &[&str]) -> Option<String> {
    let result = linear_stops(tokens)?
        .into_iter()
        .map(|stop| {
            let (output, positions) = linear_stop(stop, numbers::number)?;
            let positions = positions
                .into_iter()
                .map(|value| format!(" {value}%"))
                .collect::<String>();
            Some(format!("{output}{positions}"))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(format!("linear({})", result.join(", ")))
}

/// The components of each stop in the arguments of `linear()`.
pub(in crate::engine::css::values) fn linear_stops<'a>(
    tokens: &'a [&'a str],
) -> Option<Vec<&'a [&'a str]>> {
    let stops = tokens.split(|token| *token == ",").collect::<Vec<_>>();
    (2..=64).contains(&stops.len()).then_some(stops)
}

/// The output and the input percentages of one `linear()` stop.
pub(in crate::engine::css::values) fn linear_stop<T>(
    stop: &[&str],
    number: impl Fn(&str) -> Option<T>,
) -> Option<(T, Vec<f32>)> {
    if !(1..=3).contains(&stop.len()) {
        return None;
    }
    let mut output = None;
    let mut positions = Vec::new();
    for (index, token) in stop.iter().enumerate() {
        if let Some(number) = number(token) {
            // The && grammar permits the output before or after the
            // contiguous group of one/two input percentages, not between.
            if output.replace(number).is_some() || index != 0 && index != stop.len() - 1 {
                return None;
            }
        } else {
            positions.push(numbers::percentage(token)?);
        }
    }
    (positions.len() <= 2).then_some((output?, positions))
}
