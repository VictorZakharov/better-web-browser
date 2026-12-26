//! CSS Values 4 §§10.3, 10.5, 10.6. Evaluate only after percentages and font /
//! viewport units have their property-specific basis. No early sign inference.
//! https://www.w3.org/TR/css-values-4/#calc-functions

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Rounding {
    Nearest,
    Up,
    Down,
    ToZero,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Function {
    Round(Rounding),
    Mod,
    Rem,
    Abs,
    Sign,
    Hypot,
    Pow,
    Sqrt,
    Log,
    Exp,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Atan2,
}

impl Function {
    /// The CSS names of the functions without a rounding strategy.
    const NAMES: [(&'static str, Self); 16] = [
        ("mod", Self::Mod),
        ("rem", Self::Rem),
        ("abs", Self::Abs),
        ("sign", Self::Sign),
        ("hypot", Self::Hypot),
        ("pow", Self::Pow),
        ("sqrt", Self::Sqrt),
        ("log", Self::Log),
        ("exp", Self::Exp),
        ("sin", Self::Sin),
        ("cos", Self::Cos),
        ("tan", Self::Tan),
        ("asin", Self::Asin),
        ("acos", Self::Acos),
        ("atan", Self::Atan),
        ("atan2", Self::Atan2),
    ];

    /// Every function but `round()`, whose name does not hold its strategy.
    pub(crate) fn named(name: &str) -> Option<Self> {
        let mut names = Self::NAMES.iter();
        names.find(|(known, _)| *known == name).map(|entry| entry.1)
    }

    pub(crate) fn css_text(self, arguments: &str) -> String {
        if let Self::Round(strategy) = self {
            return format!("round({}, {arguments})", strategy.css_text());
        }
        let mut names = Self::NAMES.iter();
        let name = names.find(|entry| entry.1 == self).map_or("", |v| v.0);
        format!("{name}({arguments})")
    }

    pub(crate) fn evaluate(self, values: &[f64]) -> Option<f64> {
        if values.iter().any(|value| value.is_nan()) {
            return Some(f64::NAN);
        }
        let a = *values.first()?;
        let b = values.get(1).copied();
        match self {
            // Repeated hypot avoids the overflow of sum(x*x) on finite inputs.
            Self::Hypot => Some(values.iter().fold(0.0f64, |sum, value| sum.hypot(*value))),
            Self::Log => Some(logarithm(a, b)),
            Self::Pow | Self::Atan2 | Self::Rem | Self::Mod | Self::Round(_) => {
                Some(self.evaluate_pair(a, b?))
            }
            _ => Some(self.evaluate_one(a)),
        }
    }

    fn evaluate_one(self, value: f64) -> f64 {
        match self {
            Self::Abs => value.abs(),
            Self::Sign if value == 0.0 => value,
            Self::Sign => value.signum(),
            Self::Sqrt => value.sqrt(),
            Self::Exp => value.exp(),
            Self::Asin => value.asin(),
            Self::Acos => value.acos(),
            Self::Atan => value.atan(),
            _ => trigonometric(self, value),
        }
    }

    fn evaluate_pair(self, a: f64, b: f64) -> f64 {
        match self {
            Self::Pow if a.abs() == 1.0 && b.is_infinite() => f64::NAN,
            Self::Pow => a.powf(b),
            Self::Atan2 => a.atan2(b),
            Self::Rem => remainder(a, b),
            Self::Mod => modulus(a, b),
            Self::Round(strategy) => strategy.round(a, b.abs()),
            _ => unreachable!("function of one argument"),
        }
    }
}

pub(super) fn minimum(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_negative() || b.is_sign_negative() {
            -0.0
        } else {
            0.0
        }
    } else {
        a.min(b)
    }
}

pub(super) fn maximum(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_positive() || b.is_sign_positive() {
            0.0
        } else {
            -0.0
        }
    } else {
        a.max(b)
    }
}

pub(super) fn serialize_number(value: f64) -> String {
    if value.is_nan() {
        "NaN".into()
    } else if value == f64::INFINITY {
        "infinity".into()
    } else if value == f64::NEG_INFINITY {
        "-infinity".into()
    }
    // Preserve negative zero as math rather than depending on token round trips.
    else if value == 0.0 && value.is_sign_negative() {
        "calc(-1 * 0)".into()
    } else {
        value.to_string()
    }
}

fn trigonometric(function: Function, value: f64) -> f64 {
    // Preserve exact quadrants (90deg / .25turn), without epsilon-snapping
    // nearby author angles. Rust's sin(pi) otherwise leaves a tiny residue.
    let half_pi = std::f64::consts::FRAC_PI_2;
    if value == 0.0 {
        return if function == Function::Cos {
            1.0
        } else {
            value
        };
    }
    if value.is_finite() && value % half_pi == 0.0 {
        let quadrant = (value / half_pi).rem_euclid(4.0);
        return at_quadrant(function)[quadrant as usize];
    }
    match function {
        Function::Sin => value.sin(),
        Function::Cos => value.cos(),
        _ => value.tan(),
    }
}

/// The values at 0, 90, 180 and 270 degrees.
fn at_quadrant(function: Function) -> [f64; 4] {
    match function {
        Function::Sin => [0.0, 1.0, 0.0, -1.0],
        Function::Cos => [1.0, 0.0, -1.0, 0.0],
        _ => [0.0, f64::INFINITY, 0.0, f64::NEG_INFINITY],
    }
}

fn logarithm(value: f64, base: Option<f64>) -> f64 {
    match base {
        None => value.ln(),
        Some(base) if base <= 0.0 || base == 1.0 => f64::NAN,
        Some(base) => value.ln() / base.ln(),
    }
}

/// `rem()`: the result has the sign of the dividend.
fn remainder(value: f64, step: f64) -> f64 {
    if value.is_infinite() || step == 0.0 {
        f64::NAN
    } else if step.is_infinite() {
        value
    } else {
        value % step
    }
}

/// `mod()`: the result has the sign of the step.
fn modulus(value: f64, step: f64) -> f64 {
    if value.is_infinite() || step == 0.0 {
        return f64::NAN;
    }
    if step.is_infinite() {
        return if value.is_sign_negative() != step.is_sign_negative() {
            f64::NAN
        } else {
            value
        };
    }
    let remainder = value % step;
    if remainder == 0.0 {
        0.0f64.copysign(step)
    } else if remainder.is_sign_negative() != step.is_sign_negative() {
        remainder + step
    } else {
        remainder
    }
}

impl Rounding {
    fn css_text(self) -> &'static str {
        match self {
            Self::Nearest => "nearest",
            Self::Up => "up",
            Self::Down => "down",
            Self::ToZero => "to-zero",
        }
    }

    /// Rounds to a multiple of a step that is not negative.
    fn round(self, value: f64, step: f64) -> f64 {
        if step == 0.0 {
            return f64::NAN;
        }
        if value.is_infinite() {
            return if step.is_infinite() { f64::NAN } else { value };
        }
        if step.is_infinite() {
            return self.round_to_infinity(value);
        }
        if value % step == 0.0 {
            return value;
        }
        let multiple = self.whole(value / step);
        // Upper zero is -0, lower zero is +0; nearest ties go upward.
        if multiple == 0.0 {
            0.0f64.copysign(value)
        } else {
            multiple * step
        }
    }

    fn round_to_infinity(self, value: f64) -> f64 {
        match self {
            Self::Up if value > 0.0 => f64::INFINITY,
            Self::Down if value < 0.0 => f64::NEG_INFINITY,
            _ => 0.0f64.copysign(value),
        }
    }

    fn whole(self, quotient: f64) -> f64 {
        match self {
            Self::Nearest => {
                let lower = quotient.floor();
                if quotient - lower < 0.5 {
                    lower
                } else {
                    lower + 1.0
                }
            }
            Self::Up => quotient.ceil(),
            Self::Down => quotient.floor(),
            Self::ToZero => quotient.trunc(),
        }
    }
}
