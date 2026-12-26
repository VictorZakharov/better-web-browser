//! Decimal-exact numeric constraint machinery for number/range inputs.
//!
//! Step alignment uses integer arithmetic on decimal mantissas, so common
//! decimal steps (0.1/0.2/0.3, negative values, exponents) decide exactly.
//! Only magnitudes overflowing `i128` scaling fall back to `f64`, which is
//! documented at the call site. Mirrors the platform stepping rules:
//! https://html.spec.whatwg.org/multipage/input.html#attr-input-step

use super::control_values::parse_float_value;
use std::cmp::Ordering;

use super::control_decimal::{Decimal, decimal_to_f64};
pub(crate) use super::control_decimal::{decimal_to_string, parse_decimal};

/// Allowed value step for number/range, or `None` for `step=any`/N/A states.
/// Absent, unparseable, and non-positive steps fall back to the default
/// step of one (the constraints suite pins `step=""` with a fractional
/// value as a mismatch).
pub(crate) fn allowed_step(state: &str, step_attr: &Option<String>) -> Option<Decimal> {
    if !matches!(state, "number" | "range") {
        return None;
    }
    let default = Decimal {
        mantissa: 1,
        exp: 0,
    };
    let Some(raw) = step_attr.as_deref() else {
        return Some(default);
    };
    if raw.trim().eq_ignore_ascii_case("any") {
        return None;
    }
    let step = parse_decimal(raw).unwrap_or(default);
    if step.mantissa <= 0 {
        return Some(default);
    }
    Some(step)
}

/// Step base: valid minimum, else valid `value` attribute, else zero.
pub(crate) fn step_base(min_attr: &Option<String>, value_attr: &Option<String>) -> Decimal {
    if let Some(raw) = min_attr.as_deref()
        && let Some(base) = parse_decimal(raw)
    {
        return base;
    }
    if let Some(raw) = value_attr.as_deref()
        && let Some(base) = parse_decimal(raw)
    {
        return base;
    }
    Decimal {
        mantissa: 0,
        exp: 0,
    }
}

/// True when a computable value is not an integral multiple of step off base.
pub(crate) fn step_mismatch(value: &str, base: Decimal, step: Decimal) -> bool {
    let Some(parsed) = parse_decimal(value) else {
        return false;
    };
    let Some(difference) = parsed.sub(base) else {
        return step_mismatch_float(value, base, step);
    };
    let Some((diff, step_scaled)) = difference.align(step) else {
        return step_mismatch_float(value, base, step);
    };
    diff % step_scaled != 0
}

fn step_mismatch_float(value: &str, base: Decimal, step: Decimal) -> bool {
    // Overflow-only fallback for magnitudes beyond i128 scaling.
    let (Some(actual), Some(base), Some(step)) = (
        parse_float_value(value),
        decimal_to_f64(base),
        decimal_to_f64(step),
    ) else {
        return false;
    };
    ((actual - base) / step).fract() != 0.0
}

pub(crate) enum StepOutcome {
    Stepped(String),
    NoChange,
}

/// Runs the platform stepUp/stepDown algorithm exactly.
pub(crate) fn step_by(
    value: &str,
    min_attr: &Option<String>,
    max_attr: &Option<String>,
    step: Decimal,
    base: Decimal,
    n: i64,
    up: bool,
) -> StepOutcome {
    let minimum = min_attr.as_deref().and_then(parse_decimal);
    let maximum = max_attr.as_deref().and_then(parse_decimal);
    if let (Some(minimum), Some(maximum)) = (minimum, maximum)
        && !has_aligned_value(minimum, maximum, base, step)
    {
        return StepOutcome::NoChange;
    }
    let before = parse_decimal(value).unwrap_or(Decimal {
        mantissa: 0,
        exp: 0,
    });
    let mut stepped = step_once(before, base, step, n, up);
    if let Some(minimum) = minimum
        && compare(stepped, minimum) == Ordering::Less
    {
        stepped = ceil_multiple_decimal(minimum, base, step).unwrap_or(minimum);
    }
    if let Some(maximum) = maximum
        && compare(stepped, maximum) == Ordering::Greater
    {
        stepped = floor_multiple_decimal(maximum, base, step).unwrap_or(maximum);
    }
    let wrong_way = if up {
        Ordering::Less
    } else {
        Ordering::Greater
    };
    if compare(stepped, before) == wrong_way {
        return StepOutcome::NoChange;
    }
    StepOutcome::Stepped(decimal_to_string(stepped))
}

/// False when the closed [min, max] window is reversed or holds no aligned value, where
/// stepping is a silent no-op.
fn has_aligned_value(minimum: Decimal, maximum: Decimal, base: Decimal, step: Decimal) -> bool {
    if compare(minimum, maximum) == Ordering::Greater {
        return false;
    }
    match (
        ceil_multiple(minimum, base, step),
        floor_multiple(maximum, base, step),
    ) {
        (Some(first), Some(last)) => compare(first, last) != Ordering::Greater,
        _ => true,
    }
}

/// `n` steps from an aligned value, or to the nearest aligned value in the step's direction.
fn step_once(before: Decimal, base: Decimal, step: Decimal, n: i64, up: bool) -> Decimal {
    let stepped = if is_aligned(before, base, step).unwrap_or(false) {
        let delta = Decimal {
            mantissa: step.mantissa.checked_mul(n as i128).unwrap_or(0),
            exp: step.exp,
        };
        let delta = if up { delta } else { -delta };
        before.add_scaled(delta.mantissa, delta.exp)
    } else if up {
        ceil_multiple_decimal(before, base, step)
    } else {
        floor_multiple_decimal(before, base, step)
    };
    stepped.unwrap_or(before)
}

fn compare(left: Decimal, right: Decimal) -> Ordering {
    match left.align(right) {
        Some((left, right)) => left.cmp(&right),
        None => {
            let left = decimal_to_f64(left).unwrap_or(0.0);
            let right = decimal_to_f64(right).unwrap_or(0.0);
            left.total_cmp(&right)
        }
    }
}

fn is_aligned(value: Decimal, base: Decimal, step: Decimal) -> Option<bool> {
    let difference = value.sub(base)?;
    let (diff, step_scaled) = difference.align(step)?;
    Some(diff % step_scaled == 0)
}

fn quotients(value: Decimal, base: Decimal, step: Decimal) -> Option<(i128, i128, i32)> {
    let difference = value.sub(base)?;
    let exp = difference.exp.min(step.exp);
    let (diff, step_scaled) = difference.align(step)?;
    Some((diff, step_scaled, exp))
}

/// Smallest aligned value at or above `value`.
fn ceil_multiple_decimal(value: Decimal, base: Decimal, step: Decimal) -> Option<Decimal> {
    let (diff, step_scaled, exp) = quotients(value, base, step)?;
    let steps = diff.div_euclid(step_scaled) + i128::from(diff.rem_euclid(step_scaled) != 0);
    let scaled = steps.checked_mul(step_scaled)?;
    base.add_scaled(scaled, exp)
}

/// Largest aligned value at or below `value`.
fn floor_multiple_decimal(value: Decimal, base: Decimal, step: Decimal) -> Option<Decimal> {
    let (diff, step_scaled, exp) = quotients(value, base, step)?;
    let steps = diff.div_euclid(step_scaled);
    let scaled = steps.checked_mul(step_scaled)?;
    base.add_scaled(scaled, exp)
}

fn ceil_multiple(value: Decimal, base: Decimal, step: Decimal) -> Option<Decimal> {
    ceil_multiple_decimal(value, base, step)
}

fn floor_multiple(value: Decimal, base: Decimal, step: Decimal) -> Option<Decimal> {
    floor_multiple_decimal(value, base, step)
}

/// Range controls always choose a legal step, ties toward positive infinity.
pub(super) fn round_range_to_step(
    actual: f64,
    minimum: f64,
    maximum: f64,
    min_attr: &Option<String>,
    value_attr: &Option<String>,
    step_attr: &Option<String>,
) -> f64 {
    let Some(step) = allowed_step("range", step_attr) else {
        return actual;
    };
    let base = step_base(min_attr, value_attr);
    let Some(value) = parse_decimal(&super::control_values::number_to_string(actual)) else {
        return actual;
    };
    let mut nearest = None;
    for candidate in [
        floor_multiple(value, base, step),
        ceil_multiple(value, base, step),
    ]
    .into_iter()
    .flatten()
    .filter_map(decimal_to_f64)
    {
        if candidate < minimum || (maximum >= minimum && candidate > maximum) {
            continue;
        }
        if nearest.is_none_or(|old: f64| (candidate - actual).abs() <= (old - actual).abs()) {
            nearest = Some(candidate);
        }
    }
    nearest.unwrap_or(actual)
}

impl std::ops::Neg for Decimal {
    type Output = Decimal;

    fn neg(self) -> Decimal {
        Decimal {
            mantissa: self.mantissa.checked_neg().unwrap_or(self.mantissa),
            exp: self.exp,
        }
    }
}

/// Step mismatch for temporal states in the state's unit (days, months,
/// weeks, seconds, seconds). `step=any` never mismatches; absent,
/// unparseable, and non-positive steps fall back to the default step (one
/// day, month, or week; sixty seconds). The base is a valid minimum, else
/// the default base (1970-01-01, 1970-01, 1970-W01, midnight, epoch
/// midnight). Empty and out-of-grammar values never mismatch.
pub(crate) fn temporal_step_mismatch(
    state: &str,
    value: &str,
    min_attr: &Option<String>,
    step_attr: &Option<String>,
) -> bool {
    use super::control_temporal::{default_step_rank, step_rank};
    if value.is_empty() {
        return false;
    }
    let Some(actual) = step_rank(state, value) else {
        return false;
    };
    // Time and datetime-local ranks are millis but steps are seconds.
    let scale: i32 = if state == "time" || state == "datetime-local" {
        3
    } else {
        0
    };
    let default = Decimal {
        mantissa: if scale == 3 { 60_000 } else { 1 },
        exp: 0,
    };
    let step = match step_attr.as_deref() {
        None => default,
        Some(raw) if raw.trim().eq_ignore_ascii_case("any") => return false,
        Some(raw) => match parse_decimal(raw) {
            Some(step) if step.mantissa > 0 => Decimal {
                mantissa: step.mantissa,
                exp: step.exp.checked_add(scale).unwrap_or(step.exp),
            },
            _ => default,
        },
    };
    let base_rank = min_attr
        .as_deref()
        .and_then(|bound| step_rank(state, bound))
        .unwrap_or_else(|| default_step_rank(state));
    let Some(difference) = (Decimal {
        mantissa: actual as i128,
        exp: 0,
    })
    .sub(Decimal {
        mantissa: base_rank as i128,
        exp: 0,
    }) else {
        return false;
    };
    let Some((diff, step_scaled)) = difference.align(step) else {
        return false;
    };
    diff % step_scaled != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_steps_stay_exact() {
        let step = allowed_step("number", &Some("0.1".to_string())).expect("step");
        let base = step_base(&None, &None);
        assert!(!step_mismatch("0.3", base, step));
        assert!(step_mismatch("0.35", base, step));
        assert!(step_mismatch("-0.15", base, step));
        assert!(!step_mismatch("-0.2", base, step));
        // Min defines the base when valid.
        let based = step_base(&Some("0.5".to_string()), &None);
        assert!(!step_mismatch("0.7", based, step));
        assert!(step_mismatch("0.75", based, step));
        // step=any and unknown states have no allowed step.
        assert!(allowed_step("number", &Some("any".to_string())).is_none());
        assert!(allowed_step("text", &Some("1".to_string())).is_none());
    }

    #[test]
    fn stepping_aligns_clamps_and_holds_boundaries() {
        let one = Decimal {
            mantissa: 1,
            exp: 0,
        };
        let zero = Decimal {
            mantissa: 0,
            exp: 0,
        };
        // Unparseable values step from zero.
        assert!(matches!(
            step_by("", &None, &None, one, zero, 1, true),
            StepOutcome::Stepped(value) if value == "1"
        ));
        // Misaligned values snap before stepping counts.
        assert!(matches!(
            step_by("0.35", &None, &None, Decimal { mantissa: 1, exp: -1 }, zero, 1, true),
            StepOutcome::Stepped(value) if value == "0.4"
        ));
        // Clamping snaps to the aligned bound.
        assert!(matches!(
            step_by("9", &Some("0".to_string()), &Some("10".to_string()), Decimal { mantissa: 3, exp: 0 }, zero, 2, true),
            StepOutcome::Stepped(value) if value == "9"
        ));
        // Stepping past a maximum that forces retreat is a silent no-op.
        assert!(matches!(
            step_by("1", &None, &Some("0".to_string()), one, zero, 1, true),
            StepOutcome::NoChange
        ));
        // Reversed bounds never step.
        assert!(matches!(
            step_by(
                "5",
                &Some("10".to_string()),
                &Some("0".to_string()),
                one,
                zero,
                1,
                true
            ),
            StepOutcome::NoChange
        ));
    }
}
