//! Answers a page asks for thousands of times a second. They take node ids, return
//! a number or a boolean and have no side effects, so they need no argument list.
use super::*;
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
    let ids = match operation {
        "performanceNow" => 0,
        "parent" | "documentHead" | "documentBody" | "isConnected" | "nodeVersion" => 1,
        "isInclusiveAncestor" => 2,
        _ => return false,
    };
    let mut nodes = [0; 2];
    for (index, node) in nodes.iter_mut().enumerate().take(ids) {
        let Ok(id) = v8::Local::<v8::Uint32>::try_from(arguments.get(index as i32 + 1)) else {
            return false;
        };
        *node = id.value();
    }
    let Some(bridge) = scope.get_current_context().get_slot::<HostBridge>() else {
        return false;
    };
    let HostBridge::Document(host) = &*bridge else {
        return false;
    };
    let Some(host) = host.upgrade() else {
        return false;
    };
    let mut state = host.borrow_mut();
    let started = state.host_call_profile.start();
    let [first, second] = nodes;
    let answer = match operation {
        "performanceNow" => Answer::Number(state.performance_clock.now()),
        "parent" => Answer::Id(dom_queries::parent(&mut state, first)),
        "documentHead" => Answer::Id(dom_queries::document_head(&mut state, first)),
        "documentBody" => Answer::Id(dom_queries::document_body(&mut state, first)),
        "isConnected" => Answer::Boolean(dom_queries::is_connected(&state, first)),
        "nodeVersion" => Answer::Number(dom_queries::version(&state, first)),
        _ => Answer::Boolean(dom_queries::is_inclusive_ancestor(&state, first, second)),
    };
    state.host_call_profile.record(operation, started);
    match answer {
        Answer::Number(value) => return_value.set_double(value),
        Answer::Id(value) => return_value.set_uint32(value),
        Answer::Boolean(value) => return_value.set_bool(value),
    }
    true
}
