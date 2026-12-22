//! Standards-oriented ECMAScript module graph loading and evaluation.

use super::*;

pub(super) fn evaluate_module(
    context: &mut Context,
    host: &Rc<RefCell<HostState>>,
    outcome: &mut ScriptOutcome,
    script: &ScriptInput,
    dispatch_load: bool,
    source_loader: &mut Option<&mut DynamicScriptLoader<'_>>,
    total_bytes: &std::cell::Cell<usize>,
) -> bool {
    if let Err(error) = context.call_global("__setCurrentScript", &[JsValue::from(0)]) {
        outcome.errors.push(format!(
            "{}: clear document.currentScript: {error}",
            script.source_url
        ));
    }

    let started = Instant::now();
    let loader = Rc::clone(&host.borrow().module_loader);
    let mut result = Err("module graph could not be loaded".to_string());
    let mut pending_promise = None;
    let mut resource_failed = false;
    host.borrow_mut().document_streams.ignore_destructive += 1;
    for _ in 0..crate::limits::MAX_MODULES {
        let missing =
            match context.evaluate_module(&script.source_url, &script.code, &loader.sources()) {
                Ok(ModuleEvaluation::Missing(missing)) => missing,
                Ok(ModuleEvaluation::Fulfilled) => {
                    result = Ok(());
                    break;
                }
                Ok(ModuleEvaluation::Rejected(reason)) => {
                    result = Err(reason);
                    break;
                }
                Ok(ModuleEvaluation::Pending(promise)) => {
                    pending_promise = Some(promise);
                    result = Ok(());
                    break;
                }
                Err(error) => {
                    result = Err(error.to_string());
                    break;
                }
            };
        let Some(load) = source_loader.as_mut() else {
            resource_failed = true;
            result = Err(format!("module dependency is unavailable: {}", missing[0]));
            break;
        };
        let mut loaded_any = false;
        for url in missing {
            let source = match load(&url, ScriptKind::Module, script.fetch_options) {
                Ok(source) => source,
                Err(error) => {
                    resource_failed = true;
                    result = Err(format!("{url}: module could not be loaded: {error}"));
                    continue;
                }
            };
            if total_bytes.get().saturating_add(source.len()) > MAX_PAGE_SCRIPT_BYTES {
                result = Err(format!(
                    "{url}: module graph exceeds the {} MiB JavaScript limit",
                    MAX_PAGE_SCRIPT_BYTES / 1024 / 1024
                ));
                continue;
            }
            if loader.add_source(url, source.clone()) {
                total_bytes.set(total_bytes.get() + source.len());
            }
            loaded_any = true;
        }
        if !loaded_any {
            break;
        }
    }

    host.borrow_mut().document_streams.ignore_destructive -= 1;
    let mut error = result.err();
    let pending = if error.is_none() {
        pending_promise.is_some_and(|promise| {
            if let Err(track_error) =
                super::module_lifecycle::track_pending(promise, context, host, script)
            {
                error = Some(track_error);
                false
            } else {
                true
            }
        })
    } else {
        false
    };
    let succeeded = error.is_none() && !pending;
    if succeeded {
        outcome.executed += 1;
        host.borrow_mut().executed += 1;
    } else if let Some(error) = &error {
        outcome
            .errors
            .push(format!("{}: {error}", script.source_url));
    }
    let elapsed = started.elapsed();
    if elapsed.as_millis() >= 1 {
        outcome.diagnostics.push(format!(
            "JavaScript module {:.3} ms: {}",
            elapsed.as_secs_f64() * 1_000.0,
            script.source_url
        ));
    }
    // HTML executes a module without awaiting its evaluation promise. Top-level await neither
    // holds the element's load event nor delays DOMContentLoaded/window load.
    // https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-element
    if dispatch_load && (resource_failed || host.borrow().script_is_external(&script.node)) {
        let event_type = if resource_failed { "error" } else { "load" };
        let node_id = host.borrow_mut().id_for(&script.node);
        super::module_lifecycle::dispatch_script_event(
            context,
            outcome,
            node_id,
            event_type,
            &script.source_url,
        );
    }
    error.is_none()
}
