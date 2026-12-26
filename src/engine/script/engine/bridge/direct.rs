//! Answers a page asks for thousands of times a second. They take node ids and at most a
//! selector, return a number or a boolean and have no side effects, so they need no
//! argument list.
use super::operation::Operation;
use super::*;
use crate::engine::script::binding_helpers::sibling_id;
use crate::engine::script::host_call::dom_queries;

enum Answer {
    Number(f64),
    Id(u32),
    Boolean(bool),
}

/// Answers `operation`, or returns false to leave it to the general path, which also
/// owns every error: unusual arguments, workers and closed documents.
pub(super) fn answer(
    scope: &mut v8::PinScope,
    operation: &str,
    arguments: &v8::FunctionCallbackArguments,
    return_value: &mut v8::ReturnValue,
) -> bool {
    try_answer(scope, operation, arguments, return_value).is_some()
}

fn try_answer(
    scope: &mut v8::PinScope,
    operation: &str,
    arguments: &v8::FunctionCallbackArguments,
    return_value: &mut v8::ReturnValue,
) -> Option<()> {
    let nodes = read_nodes(arguments, node_count(operation)?)?;
    let selector = if matches!(operation, "query" | "closest" | "matches") {
        Some(read_selector(scope, arguments)?)
    } else {
        None
    };
    let selector = selector.as_deref().unwrap_or_default();
    let bridge = scope.get_current_context().get_slot::<HostBridge>()?;
    let HostBridge::Document(host) = &*bridge else {
        return None;
    };
    let host = host.upgrade()?;
    let mut state = host.borrow_mut();
    let started = state.host_call_profile.start();
    let answer = evaluate(&mut state, operation, nodes, selector);
    state.host_call_profile.record(operation, started);
    match answer {
        Answer::Number(value) => return_value.set_double(value),
        Answer::Id(value) => return_value.set_uint32(value),
        Answer::Boolean(value) => return_value.set_bool(value),
    }
    Some(())
}

/// How many node ids an operation takes, or `None` for one that the general path answers.
fn node_count(operation: &str) -> Option<usize> {
    match operation {
        "performanceNow" => Some(0),
        "parent" | "firstChild" | "lastChild" | "nextSibling" | "previousSibling"
        | "documentHead" | "documentBody" | "isConnected" | "nodeVersion" | "nodeSlot"
        | "query" | "closest" | "matches" => Some(1),
        "isInclusiveAncestor" => Some(2),
        _ => None,
    }
}

fn read_nodes(arguments: &v8::FunctionCallbackArguments, count: usize) -> Option<[u32; 2]> {
    let mut nodes = [0; 2];
    for (index, node) in nodes.iter_mut().enumerate().take(count) {
        let id = v8::Local::<v8::Uint32>::try_from(arguments.get(index as i32 + 1)).ok()?;
        *node = id.value();
    }
    Some(nodes)
}

fn read_selector(
    scope: &mut v8::PinScope,
    arguments: &v8::FunctionCallbackArguments,
) -> Option<Operation> {
    let text = arguments.get(2);
    // The general path reports what is wrong with other values.
    text.is_string().then(|| Operation::read(scope, text))
}

fn evaluate(
    state: &mut HostState,
    operation: &str,
    [first, second]: [u32; 2],
    selector: &str,
) -> Answer {
    match operation {
        "performanceNow" => Answer::Number(state.performance_clock.now()),
        "query" => Answer::Id(dom_queries::query(state, first, selector)),
        "closest" => Answer::Id(dom_queries::closest(state, first, selector)),
        "matches" => Answer::Boolean(dom_queries::matches(state, first, selector)),
        "isConnected" => Answer::Boolean(dom_queries::is_connected(state, first)),
        "nodeVersion" => Answer::Number(dom_queries::version(state, first)),
        "isInclusiveAncestor" => {
            Answer::Boolean(dom_queries::is_inclusive_ancestor(state, first, second))
        }
        _ => Answer::Id(related_node(state, operation, first)),
    }
}

fn related_node(state: &mut HostState, operation: &str, node: u32) -> u32 {
    match operation {
        "parent" => dom_queries::parent(state, node),
        "firstChild" => dom_queries::end_child(state, node, true),
        "lastChild" => dom_queries::end_child(state, node, false),
        "nextSibling" => sibling_id(state, node, true),
        "previousSibling" => sibling_id(state, node, false),
        "nodeSlot" => dom_queries::slot(state, node),
        "documentHead" => dom_queries::document_head(state, node),
        _ => dom_queries::document_body(state, node),
    }
}
