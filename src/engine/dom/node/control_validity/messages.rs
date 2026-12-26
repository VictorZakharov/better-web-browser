use super::*;

/// Actionable, category-distinguishing message; empty when valid or barred.
pub(crate) fn validation_message(node: &NodeRef, flags: &ValidityFlags) -> String {
    if !will_validate(node) || flags.valid() {
        return String::new();
    }
    if flags.custom_error {
        return node.control_state_snapshot().custom_message.clone();
    }
    if flags.value_missing {
        return "Please fill out this field.".to_string();
    }
    if flags.type_mismatch {
        return type_mismatch_message(node).to_string();
    }
    [
        (flags.pattern_mismatch, "Please match the requested format."),
        (flags.too_long, "Please shorten this text."),
        (flags.too_short, "Please lengthen this text."),
        (flags.range_underflow, "Value is below the minimum."),
        (flags.range_overflow, "Value is above the maximum."),
        (flags.step_mismatch, "Please enter a valid stepped value."),
        (flags.bad_input, "Please enter a number."),
    ]
    .into_iter()
    .find_map(|(suffers, message)| suffers.then_some(message))
    .unwrap_or("Please enter a valid value.")
    .to_string()
}

fn type_mismatch_message(node: &NodeRef) -> &'static str {
    if node.tag_name() == Some("input") {
        match node.input_state_name().as_str() {
            "email" => return "Please enter an email address.",
            "url" => return "Please enter a URL.",
            _ => {}
        }
    }
    "Please match the requested format."
}
