//! Evaluation of the media features Breeze can truthfully report.

use super::{MediaEnvironment, Truth};

mod values;
use values::range_value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Comparison {
    Less,
    LessEqual,
    Equal,
    GreaterEqual,
    Greater,
}

impl Comparison {
    fn compare(self, left: f32, right: f32) -> bool {
        match self {
            Self::Less => left < right,
            Self::LessEqual => left <= right,
            Self::Equal => (left - right).abs() < 0.001,
            Self::GreaterEqual => left >= right,
            Self::Greater => left > right,
        }
    }

    /// The operator at the start of a source, the longest one first.
    fn at_start(source: &str) -> Option<Self> {
        [
            Self::LessEqual,
            Self::GreaterEqual,
            Self::Less,
            Self::Greater,
            Self::Equal,
        ]
        .into_iter()
        .find(|operator| source.starts_with(operator.text()))
    }

    fn text(self) -> &'static str {
        match self {
            Self::Less => "<",
            Self::LessEqual => "<=",
            Self::Equal => "=",
            Self::GreaterEqual => ">=",
            Self::Greater => ">",
        }
    }
}

pub(super) fn evaluate(source: &str, environment: MediaEnvironment) -> Truth {
    let Some(source) = without_comments(source) else {
        return Truth::Unknown;
    };
    let source = source.trim();
    if source.is_empty() {
        return Truth::Unknown;
    }
    if let Some((name, value)) = source.split_once(':') {
        if value.contains(':') {
            return Truth::Unknown;
        }
        return plain(name.trim(), value.trim(), environment);
    }
    if let Some((segments, operators)) = comparisons(source) {
        return range(&segments, &operators, environment);
    }
    boolean(source, environment)
}

pub(super) fn canonical(source: &str) -> String {
    let source = without_comments(source).unwrap_or_default();
    let source = normalized_whitespace(&source);
    // Known values use CSSOM's canonical feature-name/keyword casing. Unknown
    // feature names and values are forward-compatible token streams: lowercasing
    // them would also alter quoted strings and custom function arguments.
    let known =
        evaluate(&source, MediaEnvironment::new(800.0, 600.0, 1.0, false)) != Truth::Unknown;
    let source = if known {
        source.to_ascii_lowercase()
    } else {
        source
    };
    if let Some((name, value)) = source.split_once(':') {
        let name = name.trim();
        let value = value.trim();
        let value = if known && is_aspect_ratio_name(name) {
            canonical_ratio(value)
        } else {
            value.to_string()
        };
        return format!("{name}: {value}");
    }
    if let Some((segments, operators)) = comparisons(&source) {
        let ratio_range = known && segments.iter().any(|segment| is_aspect_ratio_name(segment));
        let segment_text = |segment: &str| {
            if ratio_range && !is_aspect_ratio_name(segment) {
                canonical_ratio(segment)
            } else {
                segment.to_string()
            }
        };
        let mut result = segment_text(segments[0]);
        for (operator, segment) in operators.iter().zip(segments.iter().skip(1)) {
            result.push(' ');
            result.push_str(operator.text());
            result.push(' ');
            result.push_str(&segment_text(segment));
        }
        return result;
    }
    source
}

fn is_aspect_ratio_name(name: &str) -> bool {
    matches!(
        name.strip_prefix("min-")
            .or_else(|| name.strip_prefix("max-"))
            .unwrap_or(name),
        "aspect-ratio"
    )
}

fn canonical_ratio(value: &str) -> String {
    value
        .split_once('/')
        .map(|(numerator, denominator)| format!("{} / {}", numerator.trim(), denominator.trim()))
        .unwrap_or_else(|| value.to_string())
}

/// Whether a position is inside a string or right after a backslash.
#[derive(Default)]
struct Quoting {
    quote: Option<char>,
    escaped: bool,
}

impl Quoting {
    fn advance(&mut self, character: char) {
        if self.escaped {
            self.escaped = false;
        } else if character == '\\' {
            self.escaped = true;
        } else if self.quote == Some(character) {
            self.quote = None;
        } else if self.quote.is_none() && matches!(character, '\'' | '"') {
            self.quote = Some(character);
        }
    }
}

fn without_comments(input: &str) -> Option<String> {
    let mut result = String::with_capacity(input.len());
    let mut cursor = 0;
    let mut quoting = Quoting::default();
    while cursor < input.len() {
        if quoting.quote.is_none() && !quoting.escaped && input[cursor..].starts_with("/*") {
            let end = input[cursor + 2..].find("*/")?;
            result.push(' ');
            cursor += end + 4;
        } else {
            let character = input[cursor..].chars().next()?;
            result.push(character);
            quoting.advance(character);
            cursor += character.len_utf8();
        }
    }
    Some(result)
}

fn normalized_whitespace(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut quoting = Quoting::default();
    let mut pending_space = false;
    for character in input.chars() {
        if quoting.quote.is_none() && character.is_whitespace() {
            pending_space = true;
            continue;
        }
        if pending_space && !output.is_empty() {
            output.push(' ');
        }
        pending_space = false;
        output.push(character);
        quoting.advance(character);
    }
    output
}

fn boolean(name: &str, environment: MediaEnvironment) -> Truth {
    let name = name.trim().to_ascii_lowercase();
    let result = match name.as_str() {
        "width" | "device-width" => environment.viewport_width > 0.0,
        "height" | "device-height" => environment.viewport_height > 0.0,
        "resolution" => environment.resolution_dppx > 0.0,
        "aspect-ratio"
        | "orientation"
        | "hover"
        | "any-hover"
        | "pointer"
        | "any-pointer"
        | "prefers-color-scheme"
        | "display-mode"
        | "update"
        | "overflow-block"
        | "overflow-inline"
        | "color"
        | "color-gamut" => true,
        "prefers-reduced-motion"
        | "prefers-contrast"
        | "forced-colors"
        | "monochrome"
        | "color-index" => false,
        _ => return Truth::Unknown,
    };
    truth(result)
}

fn plain(name: &str, value: &str, environment: MediaEnvironment) -> Truth {
    let name = name.to_ascii_lowercase();
    let value = value.to_ascii_lowercase();
    if value.is_empty() {
        return Truth::Unknown;
    }
    if let Some(name) = name.strip_prefix("min-") {
        return range_feature(name, &value, Comparison::GreaterEqual, environment);
    }
    if let Some(name) = name.strip_prefix("max-") {
        return range_feature(name, &value, Comparison::LessEqual, environment);
    }
    if range_actual(&name, environment).is_some() {
        return range_feature(&name, &value, Comparison::Equal, environment);
    }
    keyword_feature(&name, &value, environment)
}

/// The features with keyword values, and the values that they recognize.
const KEYWORD_FEATURES: [(&str, &[&str]); 14] = [
    ("orientation", &["landscape", "portrait"]),
    ("hover", &["none", "hover"]),
    ("any-hover", &["none", "hover"]),
    ("pointer", &["none", "coarse", "fine"]),
    ("any-pointer", &["none", "coarse", "fine"]),
    ("prefers-color-scheme", &["dark", "light"]),
    ("prefers-reduced-motion", &["no-preference", "reduce"]),
    (
        "prefers-contrast",
        &["no-preference", "less", "more", "custom"],
    ),
    ("forced-colors", &["none", "active"]),
    (
        "display-mode",
        &[
            "browser",
            "fullscreen",
            "standalone",
            "minimal-ui",
            "window-controls-overlay",
        ],
    ),
    ("update", &["none", "slow", "fast"]),
    ("overflow-block", &["none", "scroll", "paged"]),
    ("overflow-inline", &["none", "scroll"]),
    ("color-gamut", &["srgb", "p3", "rec2020"]),
];

fn keyword_feature(name: &str, value: &str, environment: MediaEnvironment) -> Truth {
    let mut features = KEYWORD_FEATURES.iter();
    let recognized = features.any(|(known, values)| *known == name && values.contains(&value));
    if recognized {
        truth(value == actual_keyword(name, environment))
    } else {
        Truth::Unknown
    }
}

fn actual_keyword(name: &str, environment: MediaEnvironment) -> &'static str {
    match name {
        // MQ4 defines a square viewport as portrait: height >= width.
        "orientation" if environment.viewport_width > environment.viewport_height => "landscape",
        "orientation" => "portrait",
        "prefers-color-scheme" if environment.prefers_dark_color_scheme => "dark",
        "prefers-color-scheme" => "light",
        _ => fixed_keyword(name),
    }
}

/// The value of a feature that does not depend on the environment.
fn fixed_keyword(name: &str) -> &'static str {
    match name {
        "hover" | "any-hover" => "hover",
        "pointer" | "any-pointer" => "fine",
        "forced-colors" => "none",
        "display-mode" => "browser",
        "update" => "fast",
        "overflow-block" | "overflow-inline" => "scroll",
        "color-gamut" => "srgb",
        _ => "no-preference",
    }
}

fn range(segments: &[&str], operators: &[Comparison], environment: MediaEnvironment) -> Truth {
    let actual = |name| range_actual(name, environment);
    let result = match (segments, operators) {
        ([name, value], [operator]) if actual(name).is_some() => {
            return range_feature(name, value, *operator, environment);
        }
        ([value, name], [operator]) => actual(name).and_then(|actual| {
            let expected = range_value(name, value, environment)?;
            Some(operator.compare(expected, actual))
        }),
        ([lower, name, upper], [first, second]) if same_direction(*first, *second) => actual(name)
            .and_then(|actual| {
                let low = range_value(name, lower, environment)?;
                let high = range_value(name, upper, environment)?;
                Some(first.compare(low, actual) && second.compare(actual, high))
            }),
        _ => None,
    };
    result.map_or(Truth::Unknown, truth)
}

fn same_direction(first: Comparison, second: Comparison) -> bool {
    (matches!(first, Comparison::Less | Comparison::LessEqual)
        && matches!(second, Comparison::Less | Comparison::LessEqual))
        || (matches!(first, Comparison::Greater | Comparison::GreaterEqual)
            && matches!(second, Comparison::Greater | Comparison::GreaterEqual))
}

fn range_feature(
    name: &str,
    value: &str,
    comparison: Comparison,
    environment: MediaEnvironment,
) -> Truth {
    let (Some(actual), Some(expected)) = (
        range_actual(name, environment),
        range_value(name, value, environment),
    ) else {
        return Truth::Unknown;
    };
    truth(comparison.compare(actual, expected))
}

fn range_actual(name: &str, environment: MediaEnvironment) -> Option<f32> {
    match name.trim().to_ascii_lowercase().as_str() {
        "width" | "device-width" => Some(environment.viewport_width),
        "height" | "device-height" => Some(environment.viewport_height),
        "resolution" => Some(environment.resolution_dppx),
        "aspect-ratio" => Some(environment.viewport_width / environment.viewport_height),
        "color" => Some(8.0), // 8-bit sRGB raster output per color component.
        "monochrome" | "color-index" => Some(0.0),
        _ => None,
    }
}

fn comparisons(input: &str) -> Option<(Vec<&str>, Vec<Comparison>)> {
    let mut segments = Vec::new();
    let mut operators = Vec::new();
    let mut start = 0;
    let mut cursor = 0;
    let mut depth = 0_u32;
    while cursor < input.len() {
        if depth == 0
            && let Some(operator) = Comparison::at_start(&input[cursor..])
        {
            segments.push(non_empty(&input[start..cursor])?);
            operators.push(operator);
            cursor += operator.text().len();
            start = cursor;
            continue;
        }
        let character = input[cursor..].chars().next()?;
        depth = match character {
            '(' => depth + 1,
            ')' => depth.checked_sub(1)?,
            _ => depth,
        };
        cursor += character.len_utf8();
    }
    if depth != 0 || !(1..=2).contains(&operators.len()) {
        return None;
    }
    segments.push(non_empty(&input[start..])?);
    Some((segments, operators))
}

fn non_empty(segment: &str) -> Option<&str> {
    let segment = segment.trim();
    (!segment.is_empty()).then_some(segment)
}

fn truth(value: bool) -> Truth {
    if value { Truth::True } else { Truth::False }
}
