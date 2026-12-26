//! Selectedness of `select` elements and their options.

use super::*;

pub(super) fn select_operation(name: &str) -> Option<Operation> {
    let operation: Operation = match name {
        "selectSelectedIndex" => |node, _, _| JsValue::from(node.selected_index() as i32),
        "selectSetSelectedIndex" => |node, args, _| {
            set_selected_index(node, number_argument(args, 2));
            JsValue::from(node.selected_index() as i32)
        },
        "selectValue" => |node, _, _| js_string(node.select_value()),
        "selectSetValue" => |node, args, _| {
            set_select_value(node, &string_argument(args, 2));
            js_string(node.select_value())
        },
        "selectUserPick" => {
            |node, args, _| JsValue::from(node.user_pick_option(&string_argument(args, 2)))
        }
        "selectOptionIds" => |node, _, state| {
            let ids = node
                .select_options()
                .iter()
                .map(|option| state.id_for(option).to_string())
                .collect::<Vec<_>>()
                .join(",");
            js_string(ids)
        },
        _ => return None,
    };
    Some(operation)
}

pub(super) fn option_operation(name: &str) -> Option<Operation> {
    let operation: Operation = match name {
        "optionSelected" => |node, _, _| JsValue::from(node.control_state_snapshot().selectedness),
        "optionSetSelected" => |node, args, _| {
            let selected = args.get(2).and_then(JsValue::as_boolean).unwrap_or(false);
            set_option_selected(node, selected);
            JsValue::undefined()
        },
        "optionDefaultSelected" => |node, _, _| JsValue::from(node.attr("selected").is_some()),
        _ => return None,
    };
    Some(operation)
}

fn set_option_selected(node: &NodeRef, selected: bool) {
    node.update_control_state_tracked(|state| {
        state.selectedness = selected;
        state.selected_dirty = true;
    });
    if selected {
        node.enforce_single_select(node);
    }
    if let Some(select) = node.nearest_select() {
        select.run_selectedness_setting();
        select.update_control_state_tracked(|state| {
            state.reported = false;
        });
    }
}

fn number_argument(args: &[JsValue], index: usize) -> i64 {
    args.get(index)
        .and_then(JsValue::as_number)
        .map(|number| number.trunc() as i64)
        .unwrap_or(0)
}

/// Sets the selected index: clears all, then selects the match (if any) with
/// dirtiness. Out-of-range values yield no selection, even for single-select.
fn set_selected_index(select: &Node, index: i64) {
    let mut matched = false;
    for (position, option) in select.select_options().iter().enumerate() {
        let is_match = !matched && position as i64 == index;
        option.update_control_state_tracked(|state| {
            state.selectedness = is_match;
            if is_match {
                state.selected_dirty = true;
            }
        });
        matched |= is_match;
    }
    select.update_control_state_tracked(|state| {
        state.reported = false;
    });
}

/// Value setter: clears all, then selects the first option with a matching
/// value (unmatched values yield no selection).
fn set_select_value(select: &Node, value: &str) {
    let mut matched = false;
    for option in select.select_options() {
        let is_match = !matched && option.option_value() == value;
        option.update_control_state_tracked(|state| {
            state.selectedness = is_match;
            if is_match {
                state.selected_dirty = true;
            }
        });
        matched |= is_match;
    }
    select.update_control_state_tracked(|state| {
        state.reported = false;
    });
}
