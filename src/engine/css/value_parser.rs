//! Length, calc(), and color parsing.

pub(crate) use super::values::transitions::normalize_easing;
use super::*;
pub(crate) mod filter_functions;
pub(in crate::engine::css) mod math;
pub(in crate::engine::css) mod numbers;
pub(in crate::engine::css) mod time;

pub(crate) fn parse_length(value: &str) -> Option<Length> {
    let value = value.trim();
    // Bound source storage; recursive complexity is checked by the typed parser.
    if value.len() > 16_384 {
        return None;
    }
    // CSS dimensions are a single token: whitespace cannot separate the number and unit.
    // CSS Values 4 §5.4: https://www.w3.org/TR/css-values-4/#dimensions
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    let token = parser.next().ok()?.clone();
    if let Token::Function(ref name) = token {
        return if name.eq_ignore_ascii_case("calc") {
            parse_calc(value)
        } else {
            math::parse(value)
        };
    }
    parser.expect_exhausted().ok()?;
    literal_length(&token)
}

fn literal_length(token: &Token<'_>) -> Option<Length> {
    match token {
        Token::Ident(name) if name.eq_ignore_ascii_case("auto") => Some(Length::Auto),
        Token::Number { value: 0.0, .. } => Some(Length::Px(0.0)),
        Token::Percentage { unit_value, .. } if unit_value.is_finite() => {
            Some(Length::Percent(unit_value * 100.0))
        }
        Token::Dimension { value, unit, .. } if value.is_finite() => {
            dimension_length(&unit.to_ascii_lowercase(), *value)
        }
        _ => None,
    }
}

fn parse_calc(value: &str) -> Option<Length> {
    // Admission before the historical affine parser bounds its recursion
    // too. Tokenization, not raw parentheses, handles CSS comments/escapes.
    let admitted = math::parse(value)?;
    let affine = parse_calc_length(value);
    // A canceled or zero percentage is still a percentage-typed value.
    // Discarding that type accepts invalid <length>-only declarations
    // and incorrectly resolves percentages with an indefinite basis.
    Some(match affine {
        Some(value) if !admitted.has_percentage() || value.has_percentage() => value,
        _ => admitted,
    })
}

/// The length of a dimension whose unit is in lower case.
fn dimension_length(unit: &str, value: f32) -> Option<Length> {
    Some(match unit {
        "px" => Length::Px(value),
        "em" => Length::Em(value),
        "rem" => Length::Rem(value),
        "vw" | "svw" | "lvw" | "dvw" => Length::Vw(value),
        "vh" | "svh" | "lvh" | "dvh" => Length::Vh(value),
        "vmin" | "svmin" | "lvmin" | "dvmin" => Length::Vmin(value),
        "vmax" | "svmax" | "lvmax" | "dvmax" => Length::Vmax(value),
        _ => Length::Px(value * absolute_length_scale(unit)?),
    })
}

fn absolute_length_scale(unit: &str) -> Option<f32> {
    // CSS Values 4: fixed ratios to the reference pixel, including calc() terms.
    match unit {
        "pt" => Some(96.0 / 72.0),
        "pc" => Some(16.0),
        "in" => Some(96.0),
        "cm" => Some(96.0 / 2.54),
        "mm" => Some(96.0 / 25.4),
        "q" => Some(96.0 / 101.6),
        _ => None,
    }
}

pub(crate) fn parse_opacity(value: &str) -> Option<f32> {
    let opacity = numbers::number(value)
        .or_else(|| numbers::percentage(value).map(|points| points / 100.0))?;
    opacity.is_finite().then(|| opacity.clamp(0.0, 1.0))
}

pub(in crate::engine::css) fn math_number(value: &str) -> Option<f32> {
    math::number(value)
}

pub(in crate::engine::css) fn math_percentage(value: &str) -> Option<f32> {
    math::percentage(value)
}

pub(in crate::engine::css) fn math_radians(value: &str) -> Option<f32> {
    math::radians(value)
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct CalcLength {
    px: f32,
    percent: f32,
    em: f32,
    rem: f32,
    vw: f32,
    vh: f32,
    vmin: f32,
    vmax: f32,
}

impl CalcLength {
    /// A single term from a dimension whose unit is in lower case.
    fn from_dimension(unit: &str, value: f32) -> Option<Self> {
        let mut length = Self::default();
        match unit {
            "px" => length.px = value,
            "rem" => length.rem = value,
            "em" => length.em = value,
            "vw" => length.vw = value,
            "vh" => length.vh = value,
            "vmin" => length.vmin = value,
            "vmax" => length.vmax = value,
            _ => length.px = value * absolute_length_scale(unit)?,
        }
        Some(length)
    }

    fn scaled(self, factor: f32) -> Self {
        Self {
            px: self.px * factor,
            percent: self.percent * factor,
            em: self.em * factor,
            rem: self.rem * factor,
            vw: self.vw * factor,
            vh: self.vh * factor,
            vmin: self.vmin * factor,
            vmax: self.vmax * factor,
        }
    }

    fn plus(self, other: Self) -> Self {
        Self {
            px: self.px + other.px,
            percent: self.percent + other.percent,
            em: self.em + other.em,
            rem: self.rem + other.rem,
            vw: self.vw + other.vw,
            vh: self.vh + other.vh,
            vmin: self.vmin + other.vmin,
            vmax: self.vmax + other.vmax,
        }
    }

    fn into_length(self) -> Length {
        let non_zero = [
            self.px,
            self.percent,
            self.em,
            self.rem,
            self.vw,
            self.vh,
            self.vmin,
            self.vmax,
        ]
        .into_iter()
        .filter(|value| value.abs() > f32::EPSILON)
        .count();
        if non_zero <= 1 {
            if self.percent.abs() > f32::EPSILON {
                Length::Percent(self.percent)
            } else if self.em.abs() > f32::EPSILON {
                Length::Em(self.em)
            } else if self.rem.abs() > f32::EPSILON {
                Length::Rem(self.rem)
            } else if self.vw.abs() > f32::EPSILON {
                Length::Vw(self.vw)
            } else if self.vh.abs() > f32::EPSILON {
                Length::Vh(self.vh)
            } else if self.vmin.abs() > f32::EPSILON {
                Length::Vmin(self.vmin)
            } else if self.vmax.abs() > f32::EPSILON {
                Length::Vmax(self.vmax)
            } else {
                Length::Px(self.px)
            }
        } else {
            Length::Calc {
                px: self.px,
                percent: self.percent,
                em: self.em,
                rem: self.rem,
                vw: self.vw,
                vh: self.vh,
                vmin: self.vmin,
                vmax: self.vmax,
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum CalcValue {
    Number(f32),
    Length(CalcLength),
}

impl CalcValue {
    fn times(self, right: Self) -> Option<Self> {
        match (self, right) {
            (Self::Number(left), Self::Number(right)) => Some(Self::Number(left * right)),
            (Self::Length(length), Self::Number(number))
            | (Self::Number(number), Self::Length(length)) => {
                Some(Self::Length(length.scaled(number)))
            }
            _ => None,
        }
    }

    fn divided_by(self, right: Self) -> Option<Self> {
        let Self::Number(right) = right else {
            return None;
        };
        (right.abs() > f32::EPSILON).then(|| match self {
            Self::Number(left) => Self::Number(left / right),
            Self::Length(length) => Self::Length(length.scaled(1.0 / right)),
        })
    }
}

pub(super) fn parse_calc_length(value: &str) -> Option<Length> {
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    parser.expect_function_matching("calc").ok()?;
    let value = parser
        .parse_nested_block(|nested| {
            let value = parse_calc_sum(nested)?;
            nested.expect_exhausted()?;
            Ok::<_, cssparser::ParseError<'_, ()>>(value)
        })
        .ok()?;
    parser.expect_exhausted().ok()?;
    match value {
        CalcValue::Length(length) => Some(length.into_length()),
        CalcValue::Number(_) => None,
    }
}

pub(super) fn parse_calc_sum<'i, 't>(
    input: &mut Parser<'i, 't>,
) -> Result<CalcValue, cssparser::ParseError<'i, ()>> {
    let mut value = parse_calc_product(input)?;
    loop {
        let operator = if input.try_parse(|input| input.expect_delim('+')).is_ok() {
            1.0
        } else if input.try_parse(|input| input.expect_delim('-')).is_ok() {
            -1.0
        } else {
            break;
        };
        let right = parse_calc_product(input)?;
        value = match (value, right) {
            (CalcValue::Number(left), CalcValue::Number(right)) => {
                CalcValue::Number(left + operator * right)
            }
            (CalcValue::Length(left), CalcValue::Length(right)) => {
                CalcValue::Length(left.plus(right.scaled(operator)))
            }
            _ => return Err(input.new_custom_error::<(), ()>(())),
        };
    }
    Ok(value)
}

/// Whether the next factor multiplies or divides, or `None` when the product ends before it.
fn product_operator(input: &mut Parser<'_, '_>) -> Option<bool> {
    if input.try_parse(|input| input.expect_delim('*')).is_ok() {
        Some(true)
    } else if input.try_parse(|input| input.expect_delim('/')).is_ok() {
        Some(false)
    } else {
        None
    }
}

pub(super) fn parse_calc_product<'i, 't>(
    input: &mut Parser<'i, 't>,
) -> Result<CalcValue, cssparser::ParseError<'i, ()>> {
    let mut value = parse_calc_value(input)?;
    while let Some(multiply) = product_operator(input) {
        let right = parse_calc_value(input)?;
        value = if multiply {
            value.times(right)
        } else {
            value.divided_by(right)
        }
        .ok_or_else(|| input.new_custom_error::<(), ()>(()))?;
    }
    Ok(value)
}

pub(super) fn parse_calc_value<'i, 't>(
    input: &mut Parser<'i, 't>,
) -> Result<CalcValue, cssparser::ParseError<'i, ()>> {
    let token = input.next()?.clone();
    let nested = match token {
        Token::Number { value, .. } => return Ok(CalcValue::Number(value)),
        Token::Percentage { unit_value, .. } => {
            return Ok(CalcValue::Length(CalcLength {
                percent: unit_value * 100.0,
                ..CalcLength::default()
            }));
        }
        Token::Dimension { value, unit, .. } => {
            return CalcLength::from_dimension(&unit.to_ascii_lowercase(), value)
                .map(CalcValue::Length)
                .ok_or_else(|| input.new_custom_error::<(), ()>(()));
        }
        Token::ParenthesisBlock => true,
        Token::Function(name) => name.eq_ignore_ascii_case("calc"),
        _ => false,
    };
    if !nested {
        return Err(input.new_custom_error::<(), ()>(()));
    }
    input.parse_nested_block(|nested| {
        let value = parse_calc_sum(nested)?;
        nested.expect_exhausted()?;
        Ok(value)
    })
}

#[cfg(test)]
mod tests;
