//! Authoritative form-control state behind the scripted IDL attributes.
//! JS wrappers delegate here; no control value lives in a JS expando.

use super::*;
use crate::engine::dom::Node;
use crate::engine::dom::node::{control_numeric, control_validity, control_values};
mod selection;

type Operation = fn(&NodeRef, &[JsValue], &mut HostState) -> JsValue;

pub(in crate::engine::script) fn dispatch(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let Some(run) = input_operation(operation)
        .or_else(|| textarea_operation(operation))
        .or_else(|| selection::select_operation(operation))
        .or_else(|| selection::option_operation(operation))
        .or_else(|| output_operation(operation))
        .or_else(|| validation_operation(operation))
        .or_else(|| numeric_operation(operation))
    else {
        return Ok(None);
    };
    let Some(node) = state.node(argument_id(args, 1)) else {
        return Ok(Some(JsValue::undefined()));
    };
    let version = node.document_mutation_version();
    let value = run(&node, args, state);
    if node.document_mutation_version() != version {
        state.record_mutation(Some(&node), MutationKind::State);
    }
    Ok(Some(value))
}

fn input_operation(name: &str) -> Option<Operation> {
    let operation: Operation = match name {
        "inputValue" => |node, _, _| js_string(node.input_value()),
        "inputSetValue" => |node, args, _| {
            node.set_input_value(&string_argument(args, 2));
            js_string(node.input_value())
        },
        "inputSetFiles" => |node, args, _| {
            node.set_input_files(file_names(&string_argument(args, 2)));
            JsValue::undefined()
        },
        "inputUserEdit" => |node, args, state| {
            retire_pending_selection(node, state);
            JsValue::from(node.user_edit_input(&string_argument(args, 2)))
        },
        "inputDefaultValue" => |node, _, _| js_string(node.input_default_value()),
        _ => return None,
    };
    Some(operation)
}

fn textarea_operation(name: &str) -> Option<Operation> {
    let operation: Operation = match name {
        "textareaValue" => |node, _, _| js_string(node.textarea_api_value()),
        "textareaSetValue" => |node, args, _| {
            node.set_textarea_raw(&string_argument(args, 2), false);
            js_string(node.textarea_api_value())
        },
        "textareaUserEdit" => |node, args, state| {
            retire_pending_selection(node, state);
            JsValue::from(node.set_textarea_raw(&string_argument(args, 2), true))
        },
        "textareaDefaultValue" => |node, _, _| js_string(node.text_content()),
        _ => return None,
    };
    Some(operation)
}

fn output_operation(name: &str) -> Option<Operation> {
    let operation: Operation = match name {
        "outputValue" => |node, _, _| js_string(node.text_content()),
        "outputSetValue" => |node, args, _| {
            let value = string_argument(args, 2);
            // The value setter preserves the current default as the override.
            let current_default = output_default(node);
            node.update_control_state_tracked(|state| {
                state.default_override = Some(current_default);
            });
            Node::set_text_content(node, &value);
            JsValue::undefined()
        },
        "outputDefaultValue" => |node, _, _| js_string(output_default(node)),
        "outputSetDefault" => |node, args, _| {
            let value = string_argument(args, 2);
            if node.control_state_snapshot().default_override.is_none() {
                Node::set_text_content(node, &value);
            } else {
                node.update_control_state_tracked(|state| {
                    state.default_override = Some(value.clone());
                });
            }
            JsValue::undefined()
        },
        _ => return None,
    };
    Some(operation)
}

fn output_default(node: &Node) -> String {
    node.control_state_snapshot()
        .default_override
        .clone()
        .unwrap_or_else(|| node.text_content())
}

fn validation_operation(name: &str) -> Option<Operation> {
    let operation: Operation = match name {
        "formResetControls" => |node, _, state| {
            let document = state.document.clone();
            crate::engine::dom::node::control_reset::reset_owned_controls(node, &document);
            JsValue::undefined()
        },
        "controlWillValidate" => |node, _, _| JsValue::from(control_validity::will_validate(node)),
        "controlSetCustomValidity" => |node, args, _| {
            node.set_custom_message(&string_argument(args, 2));
            JsValue::undefined()
        },
        "controlPatternVerdict" => store_pattern_verdict,
        "controlReportInvalid" => |node, _, _| {
            // Marks interactive reporting; visible feedback follows.
            node.update_control_state_tracked(|state| {
                state.reported = true;
            });
            JsValue::undefined()
        },
        _ => return None,
    };
    Some(operation)
}

fn numeric_operation(name: &str) -> Option<Operation> {
    let operation: Operation = match name {
        "controlValueAsNumber" => |node, _, _| JsValue::from(value_as_number(node)),
        "controlSetValueAsNumber" => |node, args, _| {
            js_string(set_value_as_number(
                node,
                args.get(2).and_then(JsValue::as_number).unwrap_or(f64::NAN),
            ))
        },
        "controlStep" => |node, args, _| {
            js_string(step_control(
                node,
                args.get(2).and_then(JsValue::as_number).unwrap_or(1.0),
                args.get(3).and_then(JsValue::as_boolean).unwrap_or(true),
            ))
        },
        _ => return None,
    };
    Some(operation)
}

/// A beforeinput listener may have mirrored the pre-edit selection.
/// Committing native text retires that old-value snapshot before input
/// listeners can enqueue a selection against the newly committed value.
fn retire_pending_selection(node: &NodeRef, state: &mut HostState) {
    state
        .pending_selection_actions
        .retain(|action| action.node != node.id());
}

/// File bytes stay in JS File objects; only bounded basenames cross
/// into native state for value/required/layout consistency.
fn file_names(serialized: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(serialized)
        .ok()
        .filter(|names| {
            names.len() <= 128
                && names
                    .iter()
                    .all(|name| name.len() <= 255 && !name.contains(['/', '\\', '\0']))
        })
        .unwrap_or_default()
}

/// Stores a scripted pattern verdict for scopeless consumers
/// (selector matching); regexes never evaluate in this op.
fn store_pattern_verdict(node: &NodeRef, args: &[JsValue], state: &mut HostState) -> JsValue {
    let verdict = args.get(2).and_then(JsValue::as_boolean).unwrap_or(false);
    let pattern = string_argument(args, 3);
    let values: Vec<String> = args
        .get(4)
        .map(JsValue::string_value)
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    if control_validity::store_pattern_verdict(node, &pattern, values, verdict) {
        state.record_mutation(Some(node), MutationKind::State);
    }
    JsValue::undefined()
}

fn string_argument(args: &[JsValue], index: usize) -> String {
    argument_string(args, index).unwrap_or_default()
}

/// Value as a number; NaN when the API does not apply or has no value.
fn value_as_number(node: &Node) -> f64 {
    if node.tag_name() != Some("input") {
        return f64::NAN;
    }
    // Number/range only: temporal states keep their documented boundary
    // (no date parsing in this experiment).
    if !matches!(node.input_state_name().as_str(), "number" | "range") {
        return f64::NAN;
    }
    control_values_float(&node.input_value()).unwrap_or(f64::NAN)
}

fn control_values_float(value: &str) -> Option<f64> {
    control_values::parse_float_value(value)
}

/// valueAsNumber setter with spec-ordered errors, as a status document.
fn set_value_as_number(node: &Node, value: f64) -> String {
    if value.is_infinite() {
        return String::from("{\"status\":\"type\"}");
    }
    if node.tag_name() != Some("input")
        || !matches!(node.input_state_name().as_str(), "number" | "range")
    {
        return String::from("{\"status\":\"state\"}");
    }
    if value.is_nan() {
        node.set_input_value("");
    } else {
        node.set_input_value(&control_values::number_to_string(value));
    }
    String::from("{\"status\":\"ok\"}")
}

/// stepUp/stepDown with spec-ordered errors, as a status document.
fn step_control(node: &Node, n: f64, up: bool) -> String {
    let state_error = String::from("{\"status\":\"state\"}");
    if node.tag_name() != Some("input")
        || !matches!(node.input_state_name().as_str(), "number" | "range")
    {
        return state_error;
    }
    let state = node.input_state_name();
    let Some(step) = control_numeric::allowed_step(&state, &node.attr("step")) else {
        return state_error;
    };
    let base = control_numeric::step_base(&node.attr("min"), &node.attr("value"));
    let steps = n.trunc() as i64;
    match control_numeric::step_by(
        &node.input_value(),
        &node.attr("min"),
        &node.attr("max"),
        step,
        base,
        steps,
        up,
    ) {
        control_numeric::StepOutcome::Stepped(value) => {
            node.set_input_value(&value);
            String::from("{\"status\":\"ok\"}")
        }
        control_numeric::StepOutcome::NoChange => String::from("{\"status\":\"ok\"}"),
    }
}
