//! Typed, bounded calculations using cssparser. The type tag belongs to the
//! parser, not the numeric magnitude: sign(10%) is a deferred number, not px.
use super::*;
use crate::engine::css::values::math::Expression;
use std::sync::Arc;
mod consumers;
#[cfg(test)]
mod function_tests;
mod functions;
mod numeric_source;
pub(in crate::engine::css) use consumers::{
    number, number_expression, number_wide, percentage, percentage_points, radians, seconds,
    time_expression,
};
#[cfg(test)]
mod special_tests;
#[cfg(test)]
mod tests;

const MAX_DEPTH: usize = 32;
const MAX_NODES: usize = 256;
type Result<'i, T> = std::result::Result<T, cssparser::ParseError<'i, ()>>;

enum Value {
    Number(Arc<Expression>),
    Length(Arc<Expression>),
    Angle(Arc<Expression>),
    Time(Arc<Expression>),
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Number,
    Length,
    Angle,
    Time,
}

impl Value {
    fn kind(&self) -> Kind {
        match self {
            Self::Number(_) => Kind::Number,
            Self::Length(_) => Kind::Length,
            Self::Angle(_) => Kind::Angle,
            Self::Time(_) => Kind::Time,
        }
    }
    fn expression(self) -> Arc<Expression> {
        match self {
            Self::Number(value) | Self::Length(value) | Self::Angle(value) | Self::Time(value) => {
                value
            }
        }
    }
    fn typed(kind: Kind, expression: Arc<Expression>) -> Self {
        match kind {
            Kind::Number => Self::Number(expression),
            Kind::Length => Self::Length(expression),
            Kind::Angle => Self::Angle(expression),
            Kind::Time => Self::Time(expression),
        }
    }
}

#[derive(Default)]
struct Budget {
    nodes: usize,
}

fn parse_value(value: &str) -> Option<Value> {
    if value.len() > 16_384 {
        return None;
    }
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    let initial = parser.state();
    // Only a function can introduce math constants or unitless calculations.
    if !matches!(parser.next().ok()?, Token::Function(_)) {
        return None;
    }
    parser.reset(&initial);
    let result = Budget::default().value(&mut parser, 0).ok()?;
    parser.expect_exhausted().ok()?;
    Some(result)
}

// Angle consumers also accept a bare CSS dimension. Keep the same tokenizer,
// unit conversion, expression budget and exhaustive-input validation as math.
fn parse_angle_value(value: &str) -> Option<Value> {
    if value.len() > 16_384 {
        return None;
    }
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    let result = Budget::default().value(&mut parser, 0).ok()?;
    parser.expect_exhausted().ok()?;
    Some(result)
}

pub(super) fn parse(value: &str) -> Option<Length> {
    match parse_value(value)? {
        Value::Length(value) => Some(Length::Math(value)),
        _ => None,
    }
}

impl Budget {
    fn node<'i>(
        &mut self,
        input: &Parser<'i, '_>,
        node: Expression,
    ) -> Result<'i, Arc<Expression>> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(input.new_custom_error(()));
        }
        Ok(Arc::new(node))
    }

    fn sum<'i>(&mut self, input: &mut Parser<'i, '_>, depth: usize) -> Result<'i, Value> {
        let mut value = self.product(input, depth)?;
        while let Some(sign) = sum_operator(input)? {
            let right = self.product(input, depth)?;
            let kind = value.kind();
            if kind != right.kind() {
                return Err(input.new_custom_error(()));
            }
            let right = right.expression();
            let right = if sign < 0.0 {
                self.node(input, Expression::Scale(right, -1.0))?
            } else {
                right
            };
            value = Value::typed(
                kind,
                self.node(input, Expression::Sum(value.expression(), right))?,
            );
        }
        Ok(value)
    }

    fn product<'i>(&mut self, input: &mut Parser<'i, '_>, depth: usize) -> Result<'i, Value> {
        let mut value = self.value(input, depth)?;
        while let Some(multiply) = product_operator(input) {
            let right = self.value(input, depth)?;
            let kind = product_kind(multiply, value.kind(), right.kind())
                .ok_or_else(|| input.new_custom_error(()))?;
            let right = right.expression();
            let expression = if multiply {
                Expression::Product(value.expression(), right)
            } else {
                Expression::Quotient(value.expression(), right)
            };
            value = Value::typed(kind, self.node(input, expression)?);
        }
        Ok(value)
    }

    fn value<'i>(&mut self, input: &mut Parser<'i, '_>, depth: usize) -> Result<'i, Value> {
        self.nodes += 1;
        if depth > MAX_DEPTH || self.nodes > MAX_NODES {
            return Err(input.new_custom_error(()));
        }
        input.skip_whitespace();
        let start = input.position();
        let token = input.next()?.clone();
        let raw = input.slice_from(start);
        match token {
            Token::ParenthesisBlock => input.parse_nested_block(|p| {
                let value = self.sum(p, depth + 1)?;
                p.expect_exhausted()?;
                Ok(value)
            }),
            Token::Function(name) => input.parse_nested_block(|p| {
                let value = self.function(p, &name.to_ascii_lowercase(), depth + 1)?;
                p.expect_exhausted()?;
                Ok(value)
            }),
            token => {
                let (kind, expression) =
                    leaf(&token, raw).ok_or_else(|| input.new_custom_error(()))?;
                Ok(Value::typed(kind, self.node(input, expression)?))
            }
        }
    }

    fn function<'i>(
        &mut self,
        input: &mut Parser<'i, '_>,
        name: &str,
        depth: usize,
    ) -> Result<'i, Value> {
        if depth > MAX_DEPTH {
            return Err(input.new_custom_error(()));
        }
        match name {
            "calc" => self.sum(input, depth),
            "min" => self.comparison(input, Expression::Min, depth),
            "max" => self.comparison(input, Expression::Max, depth),
            "clamp" => self.clamp(input, depth),
            _ => self.extended_function(input, name, depth),
        }
    }

    fn comparison<'i>(
        &mut self,
        input: &mut Parser<'i, '_>,
        expression: fn(Vec<Arc<Expression>>) -> Expression,
        depth: usize,
    ) -> Result<'i, Value> {
        let values = input.parse_comma_separated(|p| self.sum(p, depth))?;
        let kind = common_kind(&values).ok_or_else(|| input.new_custom_error(()))?;
        let values = values.into_iter().map(Value::expression).collect();
        Ok(Value::typed(kind, self.node(input, expression(values))?))
    }

    fn clamp<'i>(&mut self, input: &mut Parser<'i, '_>, depth: usize) -> Result<'i, Value> {
        let min = self.bound(input, depth)?;
        input.expect_comma()?;
        let value = self.sum(input, depth)?;
        input.expect_comma()?;
        let max = self.bound(input, depth)?;
        let kind = value.kind();
        let mut bounds = min.iter().chain(&max);
        if bounds.any(|bound| bound.kind() != kind) {
            return Err(input.new_custom_error(()));
        }
        let expression = Expression::Clamp(
            min.map(Value::expression),
            value.expression(),
            max.map(Value::expression),
        );
        Ok(Value::typed(kind, self.node(input, expression)?))
    }

    fn bound<'i>(&mut self, input: &mut Parser<'i, '_>, depth: usize) -> Result<'i, Option<Value>> {
        if input.try_parse(|p| p.expect_ident_matching("none")).is_ok() {
            Ok(None)
        } else {
            self.sum(input, depth).map(Some)
        }
    }
}

/// The sign of the next term, or `None` when the sum ends before it.
fn sum_operator<'i>(input: &mut Parser<'i, '_>) -> Result<'i, Option<f32>> {
    let checkpoint = input.state();
    if !matches!(input.next_including_whitespace(), Ok(Token::WhiteSpace(_))) {
        input.reset(&checkpoint);
        return Ok(None);
    }
    let sign = match input.next() {
        Ok(Token::Delim('+')) => 1.0,
        Ok(Token::Delim('-')) => -1.0,
        _ => {
            input.reset(&checkpoint);
            return Ok(None);
        }
    };
    // Comments do not substitute for required CSS + / - whitespace.
    if !matches!(input.next_including_whitespace(), Ok(Token::WhiteSpace(_))) {
        return Err(input.new_custom_error(()));
    }
    Ok(Some(sign))
}

fn product_kind(multiply: bool, left: Kind, right: Kind) -> Option<Kind> {
    if right == Kind::Number {
        Some(left)
    } else if multiply {
        (left == Kind::Number).then_some(right)
    } else {
        (left == right).then_some(Kind::Number)
    }
}

/// The type shared by all arguments of a function that has some.
fn common_kind(values: &[Value]) -> Option<Kind> {
    let kind = values.first()?.kind();
    values
        .iter()
        .all(|value| value.kind() == kind)
        .then_some(kind)
}

/// The type and expression of a token that holds a whole value; `raw` is its source.
fn leaf(token: &Token<'_>, raw: &str) -> Option<(Kind, Expression)> {
    match token {
        Token::Number { .. } => {
            numeric_source::value(raw).map(|value| (Kind::Number, Expression::Number(value)))
        }
        Token::Ident(name) => constant(name).map(|value| (Kind::Number, Expression::Number(value))),
        Token::Percentage { unit_value, .. } if unit_value.is_finite() => {
            let length = Length::Percent(unit_value * 100.0);
            Some((Kind::Length, Expression::Value(length)))
        }
        Token::Dimension { unit, .. } => {
            dimension(&unit.to_ascii_lowercase(), numeric_source::value(raw)?)
        }
        _ => None,
    }
}

fn constant(name: &str) -> Option<f64> {
    const CONSTANTS: [(&str, f64); 5] = [
        ("pi", std::f64::consts::PI),
        ("e", std::f64::consts::E),
        ("infinity", f64::INFINITY),
        ("-infinity", f64::NEG_INFINITY),
        ("nan", f64::NAN),
    ];
    let mut constants = CONSTANTS.iter();
    constants
        .find(|(keyword, _)| name.eq_ignore_ascii_case(keyword))
        .map(|(_, value)| *value)
}

/// `unit` is in lower case.
fn dimension(unit: &str, value: f64) -> Option<(Kind, Expression)> {
    let angle = |radians| Some((Kind::Angle, Expression::Angle(radians)));
    match unit {
        "s" => Some((Kind::Time, Expression::Time(value))),
        "ms" => Some((Kind::Time, Expression::Time(value / 1000.0))),
        "rad" => angle(value),
        "deg" => angle(value.to_radians()),
        "grad" => angle(value * std::f64::consts::PI / 200.0),
        "turn" => angle(value * std::f64::consts::TAU),
        _ => {
            // Length storage is the existing f32 layout representation.
            // Scalars, angles and times retain f64 throughout evaluation.
            let value = value as f32;
            let length = value.is_finite().then(|| dimension_length(unit, value))??;
            Some((Kind::Length, Expression::Value(length)))
        }
    }
}
