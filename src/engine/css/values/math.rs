//! Deferred CSS comparison calculations. The containing-block percentage basis
//! must be known before choosing a branch: min(50%, 200px) is not a fixed length.
//! CSS Values 4 §10.2: https://www.w3.org/TR/css-values-4/#comp-func

use super::Length;
use std::sync::Arc;
mod functions;
pub(crate) use functions::{Function, Rounding};

#[derive(Debug, Clone, PartialEq)]
pub enum Expression {
    Number(f64),
    Angle(f64),
    Time(f64),
    Value(Length),
    Sum(Arc<Self>, Arc<Self>),
    Scale(Arc<Self>, f32),
    Min(Vec<Arc<Self>>),
    Max(Vec<Arc<Self>>),
    Clamp(Option<Arc<Self>>, Arc<Self>, Option<Arc<Self>>),
    Product(Arc<Self>, Arc<Self>),
    Quotient(Arc<Self>, Arc<Self>),
    Function(Function, Vec<Arc<Self>>),
}

impl Expression {
    pub fn into_length(self: Arc<Self>) -> Length {
        // CSS Values 4 §10.10.1: comparisons collapse only once all branches
        // have context; a percentage branch cannot be discarded early.
        if self.is_absolute()
            && let Some(value) = self.resolve(None, 0.0)
        {
            Length::Px(value)
        } else {
            Length::Math(self)
        }
    }

    fn is_absolute(&self) -> bool {
        match self {
            Self::Number(_) | Self::Angle(_) | Self::Time(_) | Self::Value(Length::Px(_)) => true,
            Self::Value(_) => false,
            Self::Sum(left, right) | Self::Product(left, right) | Self::Quotient(left, right) => {
                left.is_absolute() && right.is_absolute()
            }
            Self::Scale(value, _) => value.is_absolute(),
            Self::Min(values) | Self::Max(values) | Self::Function(_, values) => {
                values.iter().all(|v| v.is_absolute())
            }
            Self::Clamp(min, value, max) => {
                min.as_ref().is_none_or(|v| v.is_absolute())
                    && value.is_absolute()
                    && max.as_ref().is_none_or(|v| v.is_absolute())
            }
        }
    }

    pub fn resolve(&self, basis: Option<f32>, font_size: f32) -> Option<f32> {
        Some(
            self.resolve_f64(basis, font_size)?
                .clamp(-f64::from(f32::MAX), f64::from(f32::MAX)) as f32,
        )
    }

    pub(crate) fn resolve_f64(&self, basis: Option<f32>, font_size: f32) -> Option<f64> {
        let value = self.evaluate(basis, font_size)?;
        // CSS Values 4 §10.9.1: censor only at the outer calculation. NaN and
        // signed zero inside a function must still affect its parent operation.
        Some(if value.is_nan() || value == 0.0 {
            0.0
        } else {
            value.clamp(-f64::MAX, f64::MAX)
        })
    }

    fn evaluate(&self, basis: Option<f32>, font_size: f32) -> Option<f64> {
        let pair = |left: &Self, right: &Self| {
            let left = left.evaluate(basis, font_size)?;
            Some((left, right.evaluate(basis, font_size)?))
        };
        match self {
            Self::Number(value) | Self::Angle(value) | Self::Time(value) => Some(*value),
            Self::Value(length) => evaluate_length(length, basis, font_size),
            Self::Sum(left, right) => pair(left, right).map(|(left, right)| left + right),
            Self::Product(left, right) => pair(left, right).map(|(left, right)| left * right),
            Self::Quotient(left, right) => pair(left, right).map(|(left, right)| left / right),
            Self::Scale(value, scale) => value
                .evaluate(basis, font_size)
                .map(|value| value * f64::from(*scale)),
            _ => self.evaluate_function(basis, font_size),
        }
    }

    fn evaluate_function(&self, basis: Option<f32>, font_size: f32) -> Option<f64> {
        let resolve = |value: &Arc<Self>| value.evaluate(basis, font_size);
        match self {
            Self::Function(function, values) => {
                let values = values.iter().map(resolve).collect::<Option<Vec<_>>>()?;
                function.evaluate(&values)
            }
            Self::Min(values) => extreme(values.iter().map(resolve), functions::minimum),
            Self::Max(values) => extreme(values.iter().map(resolve), functions::maximum),
            Self::Clamp(minimum, value, maximum) => {
                let mut value = resolve(value)?;
                if let Some(maximum) = maximum {
                    value = functions::minimum(value, resolve(maximum)?);
                }
                // Unlike f32::clamp, CSS defines reversed bounds: minimum wins.
                if let Some(minimum) = minimum {
                    value = functions::maximum(value, resolve(minimum)?);
                }
                Some(value)
            }
            _ => unreachable!("arithmetic is evaluated by the caller"),
        }
    }

    pub fn has_percentage(&self) -> bool {
        match self {
            Self::Number(_) | Self::Angle(_) | Self::Time(_) => false,
            Self::Value(value) => value.has_percentage(),
            Self::Sum(left, right) | Self::Product(left, right) | Self::Quotient(left, right) => {
                left.has_percentage() || right.has_percentage()
            }
            Self::Scale(value, _) => value.has_percentage(),
            Self::Min(values) | Self::Max(values) | Self::Function(_, values) => {
                values.iter().any(|v| v.has_percentage())
            }
            Self::Clamp(min, value, max) => {
                min.as_ref().is_some_and(|v| v.has_percentage())
                    || value.has_percentage()
                    || max.as_ref().is_some_and(|v| v.has_percentage())
            }
        }
    }

    pub fn map_lengths(self: &Arc<Self>, map: &impl Fn(&Length) -> Length) -> Arc<Self> {
        match self.as_ref() {
            Self::Number(_) | Self::Angle(_) | Self::Time(_) => return Arc::clone(self),
            Self::Value(value) => {
                let mapped = map(value);
                return if mapped == *value {
                    Arc::clone(self)
                } else {
                    Arc::new(Self::Value(mapped))
                };
            }
            _ => {}
        }
        // Styles normalize root and viewport units independently. A tree that
        // does not contain those units must not allocate a second copy on every
        // style refresh. Immutable children are shared, never modified in place.
        let changed = std::cell::Cell::new(false);
        let mapped = self.map_children(|value| {
            let mapped = value.map_lengths(map);
            changed.set(changed.get() || !Arc::ptr_eq(value, &mapped));
            mapped
        });
        if changed.get() {
            Arc::new(mapped)
        } else {
            Arc::clone(self)
        }
    }

    fn map_children(&self, child: impl Fn(&Arc<Self>) -> Arc<Self>) -> Self {
        match self {
            Self::Number(_) | Self::Angle(_) | Self::Time(_) | Self::Value(_) => self.clone(),
            Self::Sum(left, right) => Self::Sum(child(left), child(right)),
            Self::Product(left, right) => Self::Product(child(left), child(right)),
            Self::Quotient(left, right) => Self::Quotient(child(left), child(right)),
            Self::Function(function, values) => {
                Self::Function(*function, values.iter().map(child).collect())
            }
            Self::Scale(value, scale) => Self::Scale(child(value), *scale),
            Self::Min(values) => Self::Min(values.iter().map(child).collect()),
            Self::Max(values) => Self::Max(values.iter().map(child).collect()),
            Self::Clamp(min, value, max) => Self::Clamp(
                min.as_ref().map(&child),
                child(value),
                max.as_ref().map(&child),
            ),
        }
    }

    pub fn css_text(&self) -> String {
        let list = |values: &[Arc<Self>]| {
            values
                .iter()
                .map(|v| v.css_text())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let bound = |bound: &Option<Arc<Self>>| {
            bound
                .as_ref()
                .map_or_else(|| "none".into(), |v| v.css_text())
        };
        let symbol = self.symbol();
        match self {
            Self::Number(value) => functions::serialize_number(*value),
            Self::Angle(value) | Self::Time(value) => dimension_text(*value, symbol),
            Self::Value(value) => super::super::cssom::serialize_length(value.clone()),
            Self::Sum(left, right) | Self::Product(left, right) | Self::Quotient(left, right) => {
                format!("calc({} {symbol} {})", left.css_text(), right.css_text())
            }
            Self::Scale(value, scale) => format!("calc({} * {scale})", value.css_text()),
            Self::Function(function, values) => function.css_text(&list(values)),
            Self::Min(values) | Self::Max(values) => format!("{symbol}({})", list(values)),
            Self::Clamp(min, value, max) => {
                format!(
                    "clamp({}, {}, {})",
                    bound(min),
                    value.css_text(),
                    bound(max)
                )
            }
        }
    }

    /// The unit, operator or name that tells apart expressions of the same form.
    fn symbol(&self) -> &'static str {
        match self {
            Self::Angle(_) => "rad",
            Self::Time(_) => "s",
            Self::Sum(..) => "+",
            Self::Product(..) => "*",
            Self::Quotient(..) => "/",
            Self::Min(_) => "min",
            Self::Max(_) => "max",
            _ => "",
        }
    }
}

fn evaluate_length(length: &Length, basis: Option<f32>, font_size: f32) -> Option<f64> {
    if basis.is_none() && length.has_percentage() {
        return None;
    }
    length
        .resolve(basis.unwrap_or(0.0), font_size)
        .map(f64::from)
}

fn extreme(
    mut values: impl Iterator<Item = Option<f64>>,
    pick: impl Fn(f64, f64) -> f64,
) -> Option<f64> {
    let first = values.next()??;
    values.try_fold(first, |result, value| Some(pick(result, value?)))
}

fn dimension_text(value: f64, unit: &str) -> String {
    if value.is_finite() && !(value == 0.0 && value.is_sign_negative()) {
        format!("{value}{unit}")
    } else {
        format!("calc({} * 1{unit})", functions::serialize_number(value))
    }
}
