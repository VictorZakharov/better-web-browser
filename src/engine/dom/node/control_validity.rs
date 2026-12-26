//! Single constraint-validation algorithm for script, selectors, and native
//! submission. Validity is computed on demand from authoritative control
//! state; nothing caches verdicts except short-lived query snapshots.
//!
//! Anchors: HTML §4.10.21 (validation), §4.10.5 (input states), §4.10.7/10/11
//! (select/option/textarea). Pattern matching goes through the V8 boundary in
//! [`crate::engine::pattern_eval`]; every other flag is dependency-free.

use super::control_numeric::{allowed_step, step_base, step_mismatch};
use super::control_state::ControlState;
use super::control_values::parse_float_value;
use super::control_values::parse_non_negative;
use super::{Node, NodeRef};
use crate::engine::css::selector_match::is_disabled;

/// All validity flags; `valid` is the absence of every other flag.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ValidityFlags {
    pub value_missing: bool,
    pub type_mismatch: bool,
    pub pattern_mismatch: bool,
    pub too_long: bool,
    pub too_short: bool,
    pub range_underflow: bool,
    pub range_overflow: bool,
    pub step_mismatch: bool,
    pub bad_input: bool,
    pub custom_error: bool,
}

impl ValidityFlags {
    pub(crate) fn valid(&self) -> bool {
        !(self.value_missing
            || self.type_mismatch
            || self.pattern_mismatch
            || self.too_long
            || self.too_short
            || self.range_underflow
            || self.range_overflow
            || self.step_mismatch
            || self.bad_input
            || self.custom_error)
    }

    pub(crate) fn to_json(self) -> String {
        serde_json::json!({
            "valueMissing": self.value_missing,
            "typeMismatch": self.type_mismatch,
            "patternMismatch": self.pattern_mismatch,
            "tooLong": self.too_long,
            "tooShort": self.too_short,
            "rangeUnderflow": self.range_underflow,
            "rangeOverflow": self.range_overflow,
            "stepMismatch": self.step_mismatch,
            "badInput": self.bad_input,
            "customError": self.custom_error,
            "valid": self.valid(),
        })
        .to_string()
    }
}

/// Whether the element is a candidate for constraint validation.
pub(crate) fn will_validate(node: &NodeRef) -> bool {
    if has_datalist_ancestor(node) {
        return false;
    }
    match node.tag_name() {
        Some("input") => {
            let state = node.input_state_name();
            if matches!(state.as_str(), "hidden" | "reset" | "button") {
                return false;
            }
            if is_disabled(node) {
                return false;
            }
            // Readonly bars every input state (headless Chrome 153 and the
            // constraints suite agree, including color/file/submit where
            // readonly does not otherwise apply); only checkable states
            // have no readonly IDL, so they never hit this.
            if node.attr("readonly").is_some() {
                return false;
            }
            true
        }
        Some("textarea") => {
            if is_disabled(node) {
                return false;
            }
            node.attr("readonly").is_none()
        }
        Some("select") => !is_disabled(node),
        Some("button") => is_submit_button(node) && !is_disabled(node),
        _ => false,
    }
}

/// Mutable for value-mode missing: neither disabled nor readonly. Only
/// value-mode and textarea missing require mutability; checkable, file,
/// and select missing ignore barring (constraints suite).
fn is_mutable(node: &NodeRef) -> bool {
    !is_disabled(node) && node.attr("readonly").is_none()
}

/// Submit buttons are validation candidates; reset/button are barred.
pub(crate) fn is_submit_button(node: &NodeRef) -> bool {
    if node.tag_name() != Some("button") {
        return false;
    }
    let state = node.attr("type").unwrap_or_default().to_ascii_lowercase();
    !matches!(state.as_str(), "reset" | "button")
}

fn has_datalist_ancestor(node: &NodeRef) -> bool {
    let mut ancestor = node.parent();
    while let Some(current) = ancestor {
        if current.tag_name() == Some("datalist") {
            return true;
        }
        ancestor = current.parent();
    }
    false
}

/// Where pattern verdicts come from. `Live` evaluates the regex now;
/// `Cached` reuses the verdict stored by the last scripted evaluation whose
/// (pattern, values) still match, so selector matching never re-enters V8.
pub(crate) enum PatternSource<'a> {
    Live(&'a dyn Fn(&str, &str) -> Option<bool>),
    Cached,
}

/// Computes every validity flag for the element. Flags reflect suffering
/// state even when the element is barred from constraint validation
/// (disabled or readonly controls still report patternMismatch,
/// typeMismatch, range, step, and missing states); candidacy gates
/// `will_validate`, check/report, selectors, and submission instead.
/// Datalist descendants stay fully quiet.
pub(crate) fn validity_of(node: &NodeRef, patterns: &PatternSource) -> ValidityFlags {
    let mut flags = ValidityFlags::default();
    if has_datalist_ancestor(node) {
        return flags;
    }
    let snapshot = node.control_state_snapshot();
    flags.custom_error = !snapshot.custom_message.is_empty();
    match node.tag_name() {
        Some("input") => validity_for_input(node, &snapshot, &mut flags, patterns),
        Some("textarea") => {
            let value = node.textarea_api_value();
            flags.value_missing =
                node.attr("required").is_some() && is_mutable(node) && value.is_empty();
            length_flags(node, &value, &snapshot, &mut flags);
        }
        Some("select") => {
            flags.value_missing =
                node.attr("required").is_some() && super::control_select::select_is_missing(node);
        }
        Some("button") => {}
        _ => {}
    }
    flags
}

fn validity_for_input(
    node: &NodeRef,
    snapshot: &ControlState,
    flags: &mut ValidityFlags,
    patterns: &PatternSource,
) {
    let state = node.input_state_name();
    let value = node.input_value();
    flags.value_missing = input_value_missing(node, &state, &value);
    if state == "url" && !value.is_empty() && url::Url::parse(&value).is_err() {
        flags.type_mismatch = true;
    }
    if state == "email" && !value.is_empty() {
        let multiple = node.attr("multiple").is_some();
        flags.type_mismatch = !email_matches(&value, multiple);
    }
    if matches!(
        state.as_str(),
        "text" | "search" | "tel" | "url" | "email" | "password"
    ) {
        flags.pattern_mismatch =
            !value.is_empty() && pattern_mismatch(node, &state, &value, patterns);
        length_flags(node, &value, snapshot, flags);
    }
    if matches!(state.as_str(), "number" | "range")
        || super::control_temporal::is_temporal_state(&state)
    {
        numeric_flags(node, &value, snapshot, flags);
    }
}

fn input_value_missing(node: &NodeRef, state: &str, value: &str) -> bool {
    let required = node.attr("required").is_some();
    match state {
        "checkbox" => required && !node.checked(),
        "radio" => radio_value_missing(node, required),
        "file" => required && node.control_state_snapshot().file_names.is_empty(),
        "range" | "submit" | "image" | "reset" | "button" | "hidden" => false,
        _ => required && value.is_empty() && is_mutable(node) && has_typed_value(state),
    }
}

/// Unnamed radios suffer nothing. Lone (or detached) named
/// radios decide alone; groups suffer when any member is
/// required and none is checked, reported by every member.
fn radio_value_missing(node: &NodeRef, required: bool) -> bool {
    if node.attr("name").unwrap_or_default().is_empty() {
        return false;
    }
    let group = node.radio_group();
    if group.len() <= 1 {
        required && !node.checked()
    } else {
        group.iter().any(|peer| peer.attr("required").is_some())
            && group.iter().all(|peer| !peer.checked())
    }
}

/// Whether the user enters the value of an input in this state as text, a number or a time.
fn has_typed_value(state: &str) -> bool {
    super::control_values::text_like_type(state)
        || matches!(state, "password" | "number")
        || super::control_temporal::is_temporal_state(state)
}

fn pattern_mismatch(node: &NodeRef, state: &str, value: &str, patterns: &PatternSource) -> bool {
    let Some((pattern, values)) = current_pattern_inputs(node, state, value) else {
        return false;
    };
    match patterns {
        PatternSource::Live(test) => values
            .iter()
            .any(|candidate| test(&pattern, candidate).is_some_and(|matched| !matched)),
        PatternSource::Cached => {
            cached_pattern_verdict(node, &pattern, &values).is_some_and(|matched| !matched)
        }
    }
}

/// Length flags need dirty state whose last change was a user edit.
fn length_flags(node: &NodeRef, value: &str, snapshot: &ControlState, flags: &mut ValidityFlags) {
    if !snapshot.dirty || !snapshot.user_edited {
        return;
    }
    let length = value.encode_utf16().count();
    if let Some(maximum) = node
        .attr("maxlength")
        .and_then(|limit| parse_non_negative(&limit))
        && length > maximum as usize
    {
        flags.too_long = true;
    }
    if !value.is_empty()
        && let Some(minimum) = node
            .attr("minlength")
            .and_then(|limit| parse_non_negative(&limit))
        && length < minimum as usize
    {
        flags.too_short = true;
    }
}

fn numeric_flags(node: &NodeRef, value: &str, snapshot: &ControlState, flags: &mut ValidityFlags) {
    let state = node.input_state_name();
    if state == "number" && snapshot.editing.is_some() {
        flags.bad_input = true;
    }
    if super::control_temporal::is_temporal_state(&state) {
        // Temporal bounds compare as chronological ranks; empty and
        // out-of-grammar values suffer nothing.
        if let Some((underflow, overflow)) = super::control_temporal::temporal_underflow_overflow(
            &state,
            value,
            &node.attr("min"),
            &node.attr("max"),
        ) {
            flags.range_underflow = underflow;
            flags.range_overflow = overflow;
        }
        flags.step_mismatch = super::control_numeric::temporal_step_mismatch(
            &state,
            value,
            &node.attr("min"),
            &node.attr("step"),
        );
        return;
    }
    let minimum = node.attr("min").as_deref().and_then(parse_float_value);
    let maximum = node.attr("max").as_deref().and_then(parse_float_value);
    if let Some(actual) = parse_float_value(value) {
        // Number/range are non-periodic: they never have a reversed range,
        // so plain comparisons apply even when max < min (in which case a
        // value suffers whichever bound it violates, possibly both).
        flags.range_underflow = minimum.is_some_and(|minimum| actual < minimum);
        flags.range_overflow = maximum.is_some_and(|maximum| actual > maximum);
        if let Some(step) = allowed_step(&state, &node.attr("step")) {
            let base = step_base(&node.attr("min"), &node.attr("value"));
            flags.step_mismatch = step_mismatch(value, base, step);
        }
    }
}

/// Pattern source plus the exact values to test (multiple emails split).
/// Shared by live evaluators so applicability stays in one place.
pub(crate) fn current_pattern_inputs(
    node: &Node,
    state: &str,
    value: &str,
) -> Option<(String, Vec<String>)> {
    let pattern = node.attr("pattern")?;
    let values: Vec<String> = if state == "email" && node.attr("multiple").is_some() {
        value
            .split(',')
            .map(|part| part.trim().to_string())
            .collect()
    } else {
        vec![value.to_string()]
    };
    Some((pattern, values))
}

/// Cached verdict when the stored (pattern, values) still match.
/// See `store_pattern_verdict` for the writer side.
pub(crate) fn cached_pattern_verdict(
    node: &Node,
    pattern: &str,
    values: &[String],
) -> Option<bool> {
    let snapshot = node.control_state_snapshot();
    let (cached_pattern, cached_values, verdict) = snapshot.pattern_verdict.as_ref()?;
    if cached_pattern == pattern && cached_values == values {
        return Some(*verdict);
    }
    None
}

/// Stores a scripted pattern verdict; returns true when it changed something
/// selectors may depend on (callers record a state invalidation then).
pub(crate) fn store_pattern_verdict(
    node: &Node,
    pattern: &str,
    values: Vec<String>,
    verdict: bool,
) -> bool {
    let snapshot = node.control_state_snapshot();
    let changed = snapshot.pattern_verdict.as_ref().is_none_or(
        |(cached_pattern, cached_values, cached_verdict)| {
            cached_pattern != pattern || cached_values != &values || *cached_verdict != verdict
        },
    );
    node.update_control_state_tracked(|state| {
        state.pattern_verdict = Some((pattern.to_string(), values, verdict));
    });
    changed
}
mod email;
mod messages;
use email::email_matches;
#[cfg(test)]
use email::is_valid_email;
pub(crate) use messages::validation_message;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::dom::parse;

    #[test]
    fn custom_message_round_trips_through_validity() {
        let dom = parse("<body><input required></body>");
        let input = dom.elements_named("input").next().expect("input");
        input.set_custom_message("Custom problem.");
        let flags = validity_of(
            &input,
            &PatternSource::Live(&crate::engine::pattern_eval::test_pattern),
        );
        assert!(flags.custom_error);
        assert!(flags.value_missing);
        assert!(!flags.valid());
        assert_eq!(validation_message(&input, &flags), "Custom problem.");
    }

    #[test]
    fn email_grammar_accepts_single_label_domains() {
        for valid in ["user@intranet", "a@b", "timbl@w3.org", "x.y+z@sub.domain"] {
            assert!(is_valid_email(valid), "{valid}");
        }
        for invalid in [
            "", "plain", "@b", "a@", "a@b@c", "a@-b", "a@b-", "a b@c", "ä@b",
        ] {
            assert!(!is_valid_email(invalid), "{invalid}");
        }
        assert!(email_matches("a@b, c@d", true));
        assert!(!email_matches("a@b, nope", true));
    }
}
