//! Script evaluation and bounded event-loop settlement for an owned document realm.
#[path = "csp_reporting.rs"]
pub(super) mod csp_reporting;

use super::dynamic_scripts::drain_dynamic_scripts;
use super::timer_execution::{
    TimerSlice, append_timer_summary, settle_startup_timer_slice, settle_timer_slice,
};
use super::*;
mod bindings;
mod startup_tasks;

pub fn execute(document: NodeRef, document_url: &str, scripts: &[ScriptInput]) -> ScriptOutcome {
    execute_impl(document, document_url, scripts, None)
}

pub fn execute_with_loader(
    document: NodeRef,
    document_url: &str,
    scripts: &[ScriptInput],
    dynamic_script_loader: &mut DynamicScriptLoader<'_>,
) -> ScriptOutcome {
    execute_impl(document, document_url, scripts, Some(dynamic_script_loader))
}

fn execute_impl(
    document: NodeRef,
    document_url: &str,
    scripts: &[ScriptInput],
    dynamic_script_loader: Option<&mut DynamicScriptLoader<'_>>,
) -> ScriptOutcome {
    if scripts.is_empty() {
        return ScriptOutcome::default();
    }
    ScriptRuntime::new(document, document_url)
        .execute_initial_with_loader(scripts, dynamic_script_loader)
}

pub(super) fn execute_inner(
    scripts: &[ScriptInput],
    context: &mut Context,
    host: &Rc<RefCell<HostState>>,
    total_bytes: &std::cell::Cell<usize>,
    dynamic_script_loader: &mut Option<&mut DynamicScriptLoader<'_>>,
    defer_dynamic_scripts: bool,
    request_document_lifecycle: bool,
) -> ScriptOutcome {
    let mut outcome = ScriptOutcome::default();
    if let Err(error) = bindings::initialize(context) {
        outcome.errors.push(error);
        return outcome;
    }

    start_scripts(host, scripts);
    for script in scripts {
        if runs_after_parsing(script) {
            runtime::document_lifecycle::enter_interactive(context, host, &mut outcome);
        }
        if !admit_script(host, &mut outcome, script, total_bytes) {
            break;
        }
        evaluate_script(
            context,
            host,
            &mut outcome,
            script,
            false,
            dynamic_script_loader,
            total_bytes,
        );
        super::module_lifecycle::drain(context, host, &mut outcome);
        // External and module scripts execute as event-loop tasks rather than one monolithic
        // page task. Give already-requested rendering/timer work one turn before the next script
        // task so animation-frame queues cannot grow without bound behind network execution.
        if script.node.attr("src").is_some() || script.kind == ScriptKind::Module {
            settle_one_timer(context, host, &mut outcome, total_bytes);
        }
        drain_dynamic_scripts_for_initial_task(
            context,
            host,
            &mut outcome,
            dynamic_script_loader,
            total_bytes,
            defer_dynamic_scripts,
        );
    }

    // An async-only document still completes parsing before its first external script arrives.
    let finish_lifecycle = finishes_lifecycle(scripts);
    let cleared = context.call_global("__setCurrentScript", &[JsValue::from(0)]);
    record_error(&mut outcome, "clear current script", cleared);
    if request_document_lifecycle && finish_lifecycle {
        runtime::document_lifecycle::parsing_finished(context, host, &mut outcome);
    }
    let finished = context.run_jobs();
    record_error(&mut outcome, "finish promise jobs", finished);
    super::module_lifecycle::drain(context, host, &mut outcome);
    drain_dynamic_scripts_for_initial_task(
        context,
        host,
        &mut outcome,
        dynamic_script_loader,
        total_bytes,
        defer_dynamic_scripts,
    );
    // A live document returns to its embedder for the first rendering opportunity.
    // Timer tasks must use subsequent real clock advances, not the synthetic settling
    // horizon used by the standalone execution helper. Microtasks above still complete.
    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model
    if !request_document_lifecycle {
        append_timer_summary(host, &mut outcome);
        return outcome;
    }
    startup_tasks::settle(
        context,
        host,
        &mut outcome,
        dynamic_script_loader,
        total_bytes,
        defer_dynamic_scripts,
    );

    outcome
}

/// Parsed scripts have already been prepared by the time this static document model starts
/// evaluation. Preserve HTML's "already started" flag so moving one of those elements
/// while it runs cannot enqueue and execute the same script a second time.
fn start_scripts(host: &RefCell<HostState>, scripts: &[ScriptInput]) {
    let mut state = host.borrow_mut();
    for script in scripts {
        state.mark_script_started(&script.node);
    }
    state.begin_task();
}

fn finishes_lifecycle(scripts: &[ScriptInput]) -> bool {
    scripts.is_empty() || scripts.iter().any(|script| script.finish_lifecycle)
}

fn runs_after_parsing(script: &ScriptInput) -> bool {
    script.kind == ScriptKind::Module
        || (script.node.attr("src").is_some()
            && script.node.attr("defer").is_some()
            && script.node.attr("async").is_none())
}

/// Counts a script's source against the page's limit. A module that is already loaded is free.
fn admit_script(
    host: &RefCell<HostState>,
    outcome: &mut ScriptOutcome,
    script: &ScriptInput,
    total_bytes: &std::cell::Cell<usize>,
) -> bool {
    let added_bytes = if script.kind == ScriptKind::Module
        && host.borrow().module_loader.contains(&script.source_url)
    {
        0
    } else {
        script.code.len()
    };
    if total_bytes.get().saturating_add(added_bytes) > MAX_PAGE_SCRIPT_BYTES {
        outcome.errors.push(format!(
            "{}: skipped because the page exceeds the {} MiB JavaScript limit",
            script.source_url,
            MAX_PAGE_SCRIPT_BYTES / 1024 / 1024
        ));
        return false;
    }
    total_bytes.set(total_bytes.get() + added_bytes);
    true
}

fn record_error<T>(outcome: &mut ScriptOutcome, action: &str, result: JsResult<T>) {
    if let Err(error) = result {
        outcome.errors.push(format!("{action}: {error}"));
    }
}

fn settle_one_timer(
    context: &mut Context,
    host: &Rc<RefCell<HostState>>,
    outcome: &mut ScriptOutcome,
    total_bytes: &std::cell::Cell<usize>,
) {
    let mut no_dynamic_script_loader = None;
    let script_task_timer_slice = host
        .borrow()
        .animation_frames
        .rate
        .next_after(Duration::ZERO);
    settle_timer_slice(
        context,
        host,
        outcome,
        &mut no_dynamic_script_loader,
        total_bytes,
        TimerSlice {
            advance: script_task_timer_slice,
            max_callbacks: 1,
        },
        None,
    );
}

fn drain_dynamic_scripts_for_initial_task(
    context: &mut Context,
    host: &Rc<RefCell<HostState>>,
    outcome: &mut ScriptOutcome,
    dynamic_script_loader: &mut Option<&mut DynamicScriptLoader<'_>>,
    total_bytes: &std::cell::Cell<usize>,
    defer_dynamic_scripts: bool,
) {
    if defer_dynamic_scripts {
        let mut no_dynamic_script_loader = None;
        drain_dynamic_scripts(
            context,
            host,
            outcome,
            &mut no_dynamic_script_loader,
            total_bytes,
        );
    } else {
        drain_dynamic_scripts(context, host, outcome, dynamic_script_loader, total_bytes);
    }
}

pub(super) fn execute_additional_inner(
    scripts: &[ScriptInput],
    context: &mut Context,
    host: &Rc<RefCell<HostState>>,
    total_bytes: &std::cell::Cell<usize>,
    dynamic_script_loader: &mut Option<&mut DynamicScriptLoader<'_>>,
) -> ScriptOutcome {
    let mut outcome = ScriptOutcome::default();
    start_scripts(host, scripts);
    for script in scripts {
        if !admit_script(host, &mut outcome, script, total_bytes) {
            continue;
        }
        evaluate_script(
            context,
            host,
            &mut outcome,
            script,
            true,
            dynamic_script_loader,
            total_bytes,
        );
        super::module_lifecycle::drain(context, host, &mut outcome);
        drain_dynamic_scripts(
            context,
            host,
            &mut outcome,
            dynamic_script_loader,
            total_bytes,
        );
    }

    let cleared = context.call_global("__setCurrentScript", &[JsValue::from(0)]);
    record_error(&mut outcome, "finish additional script task", cleared);
    let finished = context.run_jobs();
    record_error(
        &mut outcome,
        "finish additional script promise jobs",
        finished,
    );
    super::module_lifecycle::drain(context, host, &mut outcome);
    drain_dynamic_scripts(
        context,
        host,
        &mut outcome,
        dynamic_script_loader,
        total_bytes,
    );
    append_timer_summary(host, &mut outcome);
    outcome
}

pub(super) fn evaluate_script(
    context: &mut Context,
    host: &Rc<RefCell<HostState>>,
    outcome: &mut ScriptOutcome,
    script: &ScriptInput,
    dispatch_load: bool,
    dynamic_script_loader: &mut Option<&mut DynamicScriptLoader<'_>>,
    total_bytes: &std::cell::Cell<usize>,
) -> bool {
    if !is_allowed(context, host, outcome, script) {
        outcome
            .diagnostics
            .push("script blocked by document policy".into());
        return false;
    }
    context.register_script_origin(&script.source_url, &script.source_url, script.fetch_options);
    if script.kind == ScriptKind::Module {
        return module_evaluation::evaluate_module(
            context,
            host,
            outcome,
            script,
            dispatch_load,
            dynamic_script_loader,
            total_bytes,
        );
    }
    let node_id = host.borrow_mut().id_for(&script.node);
    let previous_script = set_current_script(
        context,
        outcome,
        script,
        node_id,
        "set document.currentScript",
    );
    let succeeded = run_classic_script(context, host, outcome, script);
    set_current_script(
        context,
        outcome,
        script,
        previous_script,
        "clear current script",
    );
    if dispatch_load {
        // Fetch success, not successful evaluation, determines the element's load event.
        // Runtime exceptions are reported separately; handlers observe restored currentScript.
        // https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-element
        super::module_lifecycle::dispatch_script_event(
            context,
            outcome,
            node_id,
            "load",
            &script.source_url,
        );
    }
    finish_parser_writes(host, total_bytes);
    succeeded
}

/// Reports a violation when the document's policy blocks the script.
fn is_allowed(
    context: &mut Context,
    host: &Rc<RefCell<HostState>>,
    outcome: &mut ScriptOutcome,
    script: &ScriptInput,
) -> bool {
    let source = crate::fetch::csp::ScriptSource {
        nonce: script.node.attr("nonce"),
        parser_inserted: script
            .node
            .element()
            .is_some_and(|element| element.script_parser_inserted.get()),
    };
    let external = host.borrow().script_is_external(&script.node);
    let allowed = if external {
        host.borrow()
            .policy
            .allows_script_url("script-src-elem", &script.source_url, 0, &source)
    } else {
        host.borrow().policy.allows_inline_script(
            source.nonce.as_deref(),
            &script.code,
            source.parser_inserted,
        )
    };
    if !allowed {
        csp_reporting::queue_script_violation(context, host, outcome, script, external);
    }
    allowed && !host.borrow().sandbox.scripts_blocked
}

/// Makes `node_id` the `document.currentScript` and returns the previous one, 0 for none.
fn set_current_script(
    context: &mut Context,
    outcome: &mut ScriptOutcome,
    script: &ScriptInput,
    node_id: u32,
    action: &str,
) -> u32 {
    match context.call_global("__setCurrentScript", &[JsValue::from(node_id)]) {
        Ok(value) => value.as_number().unwrap_or_default() as u32,
        Err(error) => {
            outcome
                .errors
                .push(format!("{}: {action}: {error}", script.source_url));
            0
        }
    }
}

fn run_classic_script(
    context: &mut Context,
    host: &Rc<RefCell<HostState>>,
    outcome: &mut ScriptOutcome,
    script: &ScriptInput,
) -> bool {
    let script_started = Instant::now();
    if let Some(session) = host.borrow_mut().parser_write_session.as_mut() {
        session.insertion_point = session.root == script.node.id();
    }
    let stream_execution = host.borrow_mut().begin_stream_script(&script.node);
    let succeeded = match context
        .eval(Source::from_bytes(&script.code).with_path(std::path::Path::new(&script.source_url)))
    {
        Ok(_) => {
            outcome.executed += 1;
            host.borrow_mut().executed += 1;
            true
        }
        Err(error) => {
            outcome
                .errors
                .push(format!("{}: {error}", script.source_url));
            false
        }
    };
    // Running a classic script ends with a microtask checkpoint, before the outer
    // execute-script-element algorithm restores currentScript and fires load.
    // https://html.spec.whatwg.org/multipage/webappapis.html#clean-up-after-running-script
    if let Err(error) = context.run_jobs() {
        outcome
            .errors
            .push(format!("{}: promise job: {error}", script.source_url));
    }
    let script_time = script_started.elapsed();
    host.borrow_mut().end_stream_script(stream_execution);
    if script_time.as_millis() >= 1 {
        outcome.diagnostics.push(format!(
            "JavaScript {:.3} ms: {}",
            script_time.as_secs_f64() * 1_000.0,
            script.source_url
        ));
    }
    succeeded
}

fn finish_parser_writes(host: &RefCell<HostState>, total_bytes: &std::cell::Cell<usize>) {
    if let Some(session) = host.borrow_mut().parser_write_session.as_mut() {
        session.insertion_point = false;
        total_bytes.set(
            total_bytes
                .get()
                .saturating_add(std::mem::take(&mut session.script_bytes)),
        );
        session.remaining_script_bytes = MAX_PAGE_SCRIPT_BYTES.saturating_sub(total_bytes.get());
    }
}
