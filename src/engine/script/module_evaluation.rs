//! Standards-oriented ECMAScript module graph loading and evaluation.

use super::module_loader::WebModuleLoader;
use super::*;

/// How far a module got, with the evaluation promise when it still is pending.
struct Graph {
    result: Result<Option<u64>, String>,
    resource_failed: bool,
}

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
    host.borrow_mut().document_streams.ignore_destructive += 1;
    let graph = evaluate_graph(context, &loader, script, source_loader, total_bytes);
    host.borrow_mut().document_streams.ignore_destructive -= 1;
    let resource_failed = graph.resource_failed;
    let pending = matches!(graph.result, Ok(Some(_)));
    let result = graph.result.and_then(|promise| match promise {
        Some(promise) => super::module_lifecycle::track_pending(promise, context, host, script),
        None => Ok(()),
    });
    if let Err(error) = &result {
        outcome
            .errors
            .push(format!("{}: {error}", script.source_url));
    } else if !pending {
        outcome.executed += 1;
        host.borrow_mut().executed += 1;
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
    result.is_ok()
}

fn evaluate_graph(
    context: &mut Context,
    loader: &WebModuleLoader,
    script: &ScriptInput,
    source_loader: &mut Option<&mut DynamicScriptLoader<'_>>,
    total_bytes: &std::cell::Cell<usize>,
) -> Graph {
    let mut graph = Graph {
        result: Err("module graph could not be loaded".into()),
        resource_failed: false,
    };
    for _ in 0..crate::limits::MAX_MODULES {
        let missing =
            match context.evaluate_module(&script.source_url, &script.code, &loader.sources()) {
                Ok(ModuleEvaluation::Missing(missing)) => missing,
                Ok(ModuleEvaluation::Fulfilled) => {
                    graph.result = Ok(None);
                    break;
                }
                Ok(ModuleEvaluation::Rejected(reason)) => {
                    graph.result = Err(reason);
                    break;
                }
                Ok(ModuleEvaluation::Pending(promise)) => {
                    graph.result = Ok(Some(promise));
                    break;
                }
                Err(error) => {
                    graph.result = Err(error.to_string());
                    break;
                }
            };
        let Some(load) = source_loader.as_mut() else {
            graph.resource_failed = true;
            graph.result = Err(format!("module dependency is unavailable: {}", missing[0]));
            break;
        };
        if !graph.load_missing(missing, load, loader, script.fetch_options, total_bytes) {
            break;
        }
    }
    graph
}

impl Graph {
    /// Returns whether any source was loaded, so that another evaluation can get further.
    fn load_missing(
        &mut self,
        missing: Vec<String>,
        load: &mut DynamicScriptLoader<'_>,
        loader: &WebModuleLoader,
        fetch_options: ScriptFetchOptions,
        total_bytes: &std::cell::Cell<usize>,
    ) -> bool {
        let mut loaded_any = false;
        for url in missing {
            let source = match load(&url, ScriptKind::Module, fetch_options) {
                Ok(source) => source,
                Err(error) => {
                    self.resource_failed = true;
                    self.result = Err(format!("{url}: module could not be loaded: {error}"));
                    continue;
                }
            };
            if total_bytes.get().saturating_add(source.len()) > MAX_PAGE_SCRIPT_BYTES {
                self.result = Err(format!(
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
        loaded_any
    }
}
