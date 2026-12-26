//! Input state classification, value sanitization, and number formatting.
//!
//! Pure string functions shared by control state, validity, and numeric APIs.

use super::Node;
use super::control_temporal::{is_temporal_state, parse_temporal};
use super::control_validity;

mod color;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InputValueMode {
    /// Hidden input: live value is the default.
    Default,
    /// Text-like, number, range: own live value with sanitization.
    Value,
    /// Checkbox/radio: `value` attribute or `"on"`.
    DefaultOn,
    /// File input: existing file engine owns the value.
    Filename,
    /// Submit/image/reset/button: `value` attribute.
    ButtonDefault,
}

/// Scoped input types with text-like value semantics.
pub(crate) fn text_like_type(state: &str) -> bool {
    matches!(
        state,
        "text" | "search" | "tel" | "url" | "email" | "password"
    )
}

/// Canonical input state: missing and invalid types select Text.
/// https://html.spec.whatwg.org/multipage/input.html#attr-input-type
pub(crate) fn canonical_input_state(raw: &str) -> String {
    let state = raw.to_ascii_lowercase();
    if matches!(
        state.as_str(),
        "hidden"
            | "text"
            | "search"
            | "tel"
            | "url"
            | "email"
            | "password"
            | "date"
            | "month"
            | "week"
            | "time"
            | "datetime-local"
            | "number"
            | "range"
            | "color"
            | "checkbox"
            | "radio"
            | "file"
            | "submit"
            | "image"
            | "reset"
            | "button"
    ) {
        return state;
    }
    "text".to_string()
}

/// Value mode for an input state name (already lowercased).
pub(crate) fn input_value_mode(state: &str) -> InputValueMode {
    if text_like_type(state)
        || matches!(
            state,
            "date" | "month" | "week" | "time" | "datetime-local" | "number" | "range" | "color"
        )
    {
        InputValueMode::Value
    } else if state == "checkbox" || state == "radio" {
        InputValueMode::DefaultOn
    } else if state == "file" {
        InputValueMode::Filename
    } else if matches!(state, "submit" | "image" | "reset" | "button") {
        InputValueMode::ButtonDefault
    } else {
        // Hidden and date/time/color states read the default; only value-mode
        // states keep a live store.
        InputValueMode::Default
    }
}

/// Runs the per-state value sanitization algorithm.
pub(crate) fn sanitize_input_value(state: &str, value: &str) -> String {
    // Email and URL strip ASCII whitespace after newlines; they precede the
    // text-like branch (`text_like_type` covers them) which only strips
    // newlines.
    if state == "email" || state == "url" {
        return strip_newlines(value)
            .trim_matches(|char| matches!(char, ' ' | '\t' | '\n' | '\x0C' | '\r'))
            .to_string();
    }
    if text_like_type(state) || state == "password" {
        return strip_newlines(value);
    }
    if state == "number" {
        return if is_strict_float(value) {
            value.to_string()
        } else {
            String::new()
        };
    }
    if state == "range" {
        if !is_strict_float(value) {
            return String::new();
        }
        return value.to_string();
    }
    if state == "color" {
        return color::sanitize(value);
    }
    if is_temporal_state(state) {
        // Out-of-grammar temporal values sanitize to empty (required
        // controls then suffer valueMissing instead of keeping garbage).
        return if parse_temporal(state, value).is_some() {
            value.to_string()
        } else {
            String::new()
        };
    }
    value.to_string()
}

/// Strict float validity: no surrounding (or interior) ASCII whitespace.
/// The lenient parser skips whitespace, but sanitization keeps the value
/// only when it is already a valid floating-point number.
pub(crate) fn is_strict_float(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('+')
        && !value.ends_with('.')
        && !value.contains(".e")
        && !value.contains(".E")
        && !value
            .bytes()
            .any(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\x0C' | b'\r'))
        && is_valid_float(value)
}

pub(crate) fn strip_newlines(value: &str) -> String {
    value.replace("\r\n", "").replace(['\r', '\n'], "")
}

/// HTML non-negative integer parsing consumes a signed decimal prefix.
/// https://html.spec.whatwg.org/multipage/common-microsyntaxes.html#rules-for-parsing-non-negative-integers
pub(crate) fn parse_non_negative(value: &str) -> Option<u64> {
    let trimmed = value.trim_start_matches([' ', '\t', '\n', '\x0C', '\r']);
    let negative = trimmed.starts_with('-');
    let unsigned = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
    let digit_count = unsigned.bytes().take_while(u8::is_ascii_digit).count();
    if digit_count == 0 {
        return None;
    }
    let parsed: u64 = unsigned[..digit_count].parse().ok()?;
    (!negative || parsed == 0).then_some(parsed)
}

/// Textarea API normalization: CRLF and CR become LF.
pub(crate) fn normalize_newlines(value: &str) -> String {
    value.replace("\r\n", "\n").replace('\r', "\n")
}

/// Floating-point grammar from the HTML "rules for parsing floating-point
/// number values": optional sign, digits with optional fraction, optional
/// exponent. Infinities and NaN spellings are not valid.
pub(crate) fn is_valid_float(value: &str) -> bool {
    parse_float_value(value).is_some()
}

pub(crate) fn parse_float_value(value: &str) -> Option<f64> {
    let trimmed = value.trim_matches(|char| matches!(char, ' ' | '\t' | '\n' | '\x0C' | '\r'));
    if !is_float_syntax(trimmed.as_bytes()) {
        return None;
    }
    let parsed: f64 = trimmed.parse().ok()?;
    parsed.is_finite().then_some(parsed)
}

fn is_float_syntax(bytes: &[u8]) -> bool {
    let rest = skip_sign(bytes);
    let (integer_digits, mut rest) = skip_digits(rest);
    let mut fraction_digits = 0;
    if let Some(fraction) = rest.strip_prefix(b".") {
        (fraction_digits, rest) = skip_digits(fraction);
    }
    if integer_digits + fraction_digits == 0 {
        return false;
    }
    if let [b'e' | b'E', exponent @ ..] = rest {
        let (exponent_digits, after) = skip_digits(skip_sign(exponent));
        return exponent_digits > 0 && after.is_empty();
    }
    rest.is_empty()
}

fn skip_sign(bytes: &[u8]) -> &[u8] {
    match bytes {
        [b'+' | b'-', rest @ ..] => rest,
        _ => bytes,
    }
}

/// The number of leading digits, and what follows them.
fn skip_digits(bytes: &[u8]) -> (usize, &[u8]) {
    let count = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    (count, &bytes[count..])
}

/// Serializes a finite float like the platform number-to-string rule:
/// shortest round-trip digits, plain notation for magnitudes in
/// (1e-6, 1e21], exponential otherwise.
pub(crate) fn number_to_string(value: f64) -> String {
    debug_assert!(value.is_finite(), "only finite values serialize");
    if value == 0.0 {
        return "0".to_string();
    }
    let (digits, point) = decimal_digits(value);
    let mut out = String::new();
    if value.is_sign_negative() {
        out.push('-');
    }
    if point <= -6 || point > 21 {
        push_exponential(&mut out, &digits, point - 1);
    } else if point <= 0 {
        out.push_str("0.");
        out.push_str(&"0".repeat((-point) as usize));
        out.push_str(&digits);
    } else if point as usize >= digits.len() {
        out.push_str(&digits);
        out.push_str(&"0".repeat(point as usize - digits.len()));
    } else {
        out.push_str(&digits[..point as usize]);
        out.push('.');
        out.push_str(&digits[point as usize..]);
    }
    out
}

/// The shortest round-trip digits of a nonzero value, via Rust's Display, and the position of
/// its decimal point relative to the first of them.
fn decimal_digits(value: f64) -> (String, i32) {
    let plain = format!("{value}");
    let (digits, point) = if plain.contains('e') {
        let debug = format!("{value:.17e}");
        let (mantissa, exponent) = debug.split_once('e').unwrap_or((debug.as_str(), "0"));
        let exponent: i32 = exponent.parse().unwrap_or(0);
        let digits: String = mantissa
            .trim_start_matches('-')
            .chars()
            .filter(|char| *char != '.')
            .collect();
        (digits, exponent + 1)
    } else {
        let body = plain.trim_start_matches('-');
        let (before, after) = body.split_once('.').unwrap_or((body, ""));
        let int_part = before.trim_start_matches('0');
        let point = if int_part.is_empty() {
            -((after.len() - after.trim_start_matches('0').len()) as i32)
        } else {
            int_part.len() as i32
        };
        let combined = format!("{before}{after}");
        (combined.trim_start_matches('0').to_string(), point)
    };
    match digits.trim_end_matches('0') {
        "" => ("0".to_string(), point),
        digits => (digits.to_string(), point),
    }
}

fn push_exponential(out: &mut String, digits: &str, exponent: i32) {
    out.push(digits.chars().next().unwrap_or('0'));
    if digits.len() > 1 {
        out.push('.');
        out.push_str(&digits[1..]);
    }
    out.push('e');
    if exponent >= 0 {
        out.push('+');
    }
    out.push_str(&exponent.to_string());
}

/// Warms the stored pattern verdict from the current inputs using the
/// process pattern engine (its own isolate, Unicode-sets semantics).
/// Already-warm, inapplicable, empty, and pattern-less inputs are cheap
/// no-ops; the store itself is idempotent. Returns true when the stored
/// verdict changed, so callers invalidate exactly then.
///
/// Never evaluates while a page isolate is entered on this thread (it
/// returns false there); scripted writes refresh their verdict on their own
/// realm instead (`refreshPatternVerdict` in `forms_validity.js`), and
/// validity reads evaluate on the calling realm (`controlValidation`).
pub(crate) fn refresh_pattern_verdict(node: &Node) -> bool {
    if crate::engine::pattern_eval::page_isolate_entered() {
        return false;
    }
    if node.tag_name() != Some("input") {
        return false;
    }
    let state = node.input_state_name();
    // Same applicability as the validity algorithm's pattern branch: an
    // empty value never mismatches, so it needs no verdict.
    if !matches!(
        state.as_str(),
        "text" | "search" | "tel" | "url" | "email" | "password"
    ) {
        return false;
    }
    let value = node.input_value();
    if value.is_empty() {
        return false;
    }
    let Some((pattern, values)) = control_validity::current_pattern_inputs(node, &state, &value)
    else {
        return false;
    };
    if control_validity::cached_pattern_verdict(node, &pattern, &values).is_some() {
        return false;
    }
    let verdict = values.iter().all(|candidate| {
        crate::engine::pattern_eval::test_pattern(&pattern, candidate).unwrap_or(true)
    });
    control_validity::store_pattern_verdict(node, &pattern, values, verdict)
}

#[cfg(test)]
mod tests;
