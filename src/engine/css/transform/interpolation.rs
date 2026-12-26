//! CSS Transforms 1 §11–13: identity padding, primitive interpolation, then matrix fallback.
//! Percentage translations remain deferred; they must not become pixels at parse time.
use super::*;
use crate::engine::css::values::math::Expression;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
mod matrix;

const MAX_PARSED_ENDPOINTS: usize = 128;

/// `parse_transform`, remembered: a running animation interpolates the same endpoints every
/// frame.
fn parse_endpoint(value: &str) -> Option<Rc<TransformList>> {
    thread_local! {
        static PARSED: RefCell<HashMap<String, Option<Rc<TransformList>>>> = RefCell::default();
    }
    PARSED.with_borrow_mut(|parsed| {
        if let Some(known) = parsed.get(value) {
            return known.clone();
        }
        let list = parse_transform(value).map(Rc::new);
        if parsed.len() >= MAX_PARSED_ENDPOINTS {
            parsed.clear();
        }
        if value.len() <= 1024 {
            parsed.insert(value.to_owned(), list.clone());
        }
        list
    })
}

pub(crate) fn interpolate(from: &str, to: &str, progress: f64) -> Option<String> {
    if !progress.is_finite() || progress.abs() > f64::from(f32::MAX) {
        return None;
    }
    let first = parse_endpoint(from)?;
    let last = parse_endpoint(to)?;
    if first.is_none() && last.is_none() {
        return Some("none".into());
    }
    if progress == 0.0 {
        return Some(serialize_transform(&first));
    }
    if progress == 1.0 {
        return Some(serialize_transform(&last));
    }
    serialize_admitted(TransformList(blend_lists(&first.0, &last.0, progress)?))
}

fn blend_lists(first: &[Operation], last: &[Operation], progress: f64) -> Option<Vec<Operation>> {
    let mut result = Vec::new();
    for index in 0..first.len().max(last.len()) {
        let operation = |list: &[Operation], other: &[Operation]| {
            let known = list.get(index).cloned();
            known.unwrap_or_else(|| identity(&other[index]))
        };
        let a = operation(first, last);
        let b = operation(last, first);
        if let Some(value) = primitive(&a, &b, progress) {
            result.push(value);
            continue;
        }
        let a = &first[index.min(first.len())..];
        let b = &last[index.min(last.len())..];
        if let Some(translation) = blend_translations(a, b, progress) {
            result.push(translation);
        } else {
            result.extend(matrix::interpolate(a, b, progress)?);
        }
        break;
    }
    Some(result)
}

/// Blends the sums of two lists that hold only translations.
fn blend_translations(a: &[Operation], b: &[Operation], progress: f64) -> Option<Operation> {
    if !a
        .iter()
        .chain(b)
        .all(|v| matches!(v, Operation::Translate(_)))
    {
        return None;
    }
    let axis = |list: &[Operation], x| {
        let values = list
            .iter()
            .map(|v| {
                let Operation::Translate(v) = v else {
                    unreachable!()
                };
                Arc::new(Expression::Value(if x { v.x.clone() } else { v.y.clone() }))
            })
            .collect::<Vec<_>>();
        sum(&values)
    };
    let blend = |x| {
        Length::Math(Arc::new(Expression::Sum(
            Arc::new(Expression::Scale(axis(a, x), (1.0 - progress) as f32)),
            Arc::new(Expression::Scale(axis(b, x), progress as f32)),
        )))
    };
    Some(Operation::Translate(TranslateOperation {
        x: blend(true),
        y: blend(false),
    }))
}

fn serialize_admitted(result: TransformList) -> Option<String> {
    // Plain numbers and lengths always pass admission.
    let plain = result.0.len() <= 16 && result.0.iter().all(is_plain);
    let result = serialize_transform(&result);
    if plain {
        return Some(result);
    }
    // Composed authored expressions can exceed the ordinary admission budget.
    // Keep its fail-closed contract; a rejected interpolation stays discrete.
    parse_transform(&result)?;
    Some(result)
}

fn is_plain(operation: &Operation) -> bool {
    match operation {
        Operation::Translate(translate) => [&translate.x, &translate.y]
            .into_iter()
            .all(|length| matches!(length, Length::Px(value) if value.is_finite())),
        Operation::Scale(values) | Operation::Skew(values) => {
            values.iter().all(|value| value.is_finite())
        }
        Operation::Rotate(value) => value.is_finite(),
        Operation::Matrix(_) => false,
    }
}

fn primitive(a: &Operation, b: &Operation, p: f64) -> Option<Operation> {
    let number = |a: f32, b: f32| {
        let v = f64::from(a) * (1.0 - p) + f64::from(b) * p;
        (v.is_finite() && v.abs() <= f64::from(f32::MAX)).then_some(v as f32)
    };
    let pair = |a: &[f32; 2], b: &[f32; 2]| Some([number(a[0], b[0])?, number(a[1], b[1])?]);
    match (a, b) {
        (Operation::Translate(a), Operation::Translate(b)) => {
            Some(Operation::Translate(TranslateOperation {
                x: blend_length(&a.x, &b.x, p),
                y: blend_length(&a.y, &b.y, p),
            }))
        }
        (Operation::Scale(a), Operation::Scale(b)) => pair(a, b).map(Operation::Scale),
        (Operation::Rotate(a), Operation::Rotate(b)) => number(*a, *b).map(Operation::Rotate),
        (Operation::Skew(a), Operation::Skew(b)) => pair(a, b).map(Operation::Skew),
        _ => None,
    }
}

fn identity(operation: &Operation) -> Operation {
    match operation {
        Operation::Translate(_) => Operation::Translate(TranslateOperation {
            x: Length::Px(0.0),
            y: Length::Px(0.0),
        }),
        Operation::Scale(_) => Operation::Scale([1.0, 1.0]),
        Operation::Rotate(_) => Operation::Rotate(0.0),
        Operation::Skew(_) => Operation::Skew([0.0, 0.0]),
        Operation::Matrix(_) => Operation::Matrix(crate::engine::affine::Affine2D::IDENTITY),
    }
}

fn blend_length(a: &Length, b: &Length, p: f64) -> Length {
    values::length_interpolation::blend(a, b, p)
}

fn sum(values: &[Arc<Expression>]) -> Arc<Expression> {
    match values {
        [] => Arc::new(Expression::Value(Length::Px(0.0))),
        [value] => Arc::clone(value),
        _ => {
            let middle = values.len() / 2;
            Arc::new(Expression::Sum(
                sum(&values[..middle]),
                sum(&values[middle..]),
            ))
        }
    }
}

#[cfg(test)]
mod tests;
