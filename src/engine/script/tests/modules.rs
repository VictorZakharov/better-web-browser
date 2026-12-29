use super::*;
use std::time::Duration;

#[test]
fn module_graph_resolves_relative_imports_and_import_meta_url() {
    let fetch_options = ScriptFetchOptions::for_element(
        ScriptKind::Module,
        Some("use-credentials"),
        Some("no-referrer"),
    );
    let dom = crate::engine::dom::parse_with_scripting(
        "<body><div>pending</div><script type=module></script></body>",
        true,
    );
    let input = ScriptInput {
        node: dom.elements_named("script").next().unwrap(),
        source_url: "https://example.com/scripts/main.js".into(),
        code: r#"
            import { answer } from './dependency.js';
            document.querySelector('div').textContent =
                answer + '|' + import.meta.url + '|' + (document.currentScript === null);
        "#
        .into(),
        kind: ScriptKind::Module,
        fetch_options,
        finish_lifecycle: true,
    };
    let mut requests = Vec::new();
    let mut loader = |url: &str, kind: ScriptKind, options: ScriptFetchOptions| {
        requests.push((url.to_string(), kind, options));
        match url {
            "https://example.com/scripts/dependency.js" => {
                Ok("export { answer } from './answer.js';".into())
            }
            "https://example.com/scripts/answer.js" => Ok("export const answer = 42;".into()),
            _ => Err(format!("unexpected module URL: {url}")),
        }
    };

    let outcome = execute_with_loader(
        dom.document.clone(),
        "https://example.com/",
        &[input],
        &mut loader,
    );

    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(outcome.executed, 1);
    assert_eq!(
        requests,
        [
            (
                "https://example.com/scripts/dependency.js".into(),
                ScriptKind::Module,
                fetch_options,
            ),
            (
                "https://example.com/scripts/answer.js".into(),
                ScriptKind::Module,
                fetch_options,
            )
        ]
    );
    assert_eq!(
        dom.elements_named("div").next().unwrap().text_content(),
        "42|https://example.com/scripts/main.js|true"
    );
}

#[test]
fn bare_module_specifiers_fail_without_running_the_module_body() {
    let dom = crate::engine::dom::parse_with_scripting(
        "<body><div>unchanged</div><script type=module></script></body>",
        true,
    );
    let input = ScriptInput {
        node: dom.elements_named("script").next().unwrap(),
        source_url: "https://example.com/main.js".into(),
        code: "import value from 'unmapped-package'; document.querySelector('div').textContent = value;".into(),
        kind: ScriptKind::Module,
        fetch_options: ScriptFetchOptions::for_kind(ScriptKind::Module),
        finish_lifecycle: true,
    };
    let outcome = execute(dom.document.clone(), "https://example.com/", &[input]);

    assert_eq!(outcome.executed, 0);
    assert!(
        outcome
            .errors
            .iter()
            .any(|error| error.contains("bare module specifier")),
        "{:?}",
        outcome.errors
    );
    assert_eq!(
        dom.elements_named("div").next().unwrap().text_content(),
        "unchanged"
    );
}

#[test]
fn import_map_resolves_bare_static_dependency_before_module_evaluation() {
    let dom = crate::engine::dom::parse_with_scripting(
        "<body><div>pending</div><script type=module></script></body>",
        true,
    );
    let input = ScriptInput {
        node: dom.elements_named("script").next().unwrap(),
        source_url: "https://example.com/app/main.js".into(),
        code: "import {answer} from 'lib'; document.querySelector('div').textContent = answer;"
            .into(),
        kind: ScriptKind::Module,
        fetch_options: ScriptFetchOptions::for_kind(ScriptKind::Module),
        finish_lifecycle: true,
    };
    let mut runtime = ScriptRuntime::new(dom.document.clone(), "https://example.com/");
    assert!(
        runtime
            .install_import_map(
                r#"{"imports":{"lib":"./mapped.js"}}"#,
                "https://example.com/"
            )
            .unwrap()
            .is_empty()
    );
    let mut fetched = Vec::new();
    let mut loader = |url: &str, kind: ScriptKind, _: ScriptFetchOptions| {
        assert_eq!(kind, ScriptKind::Module);
        fetched.push(url.to_owned());
        Ok("export const answer = 42;".into())
    };
    let outcome = runtime.execute_initial_with_loader(&[input], Some(&mut loader));
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(fetched, ["https://example.com/mapped.js"]);
    assert_eq!(
        dom.elements_named("div").next().unwrap().text_content(),
        "42"
    );
}

#[test]
fn import_map_resolves_bare_dynamic_dependency() {
    let dom = crate::engine::dom::parse_with_scripting(
        "<body><div>pending</div><script></script></body>",
        true,
    );
    let input = ScriptInput {
        node: dom.elements_named("script").next().unwrap(),
        source_url: "https://example.com/app/start.js".into(),
        code:
            "import('lib').then(value => document.querySelector('div').textContent = value.answer);"
                .into(),
        kind: ScriptKind::Classic,
        fetch_options: ScriptFetchOptions::for_kind(ScriptKind::Classic),
        finish_lifecycle: false,
    };
    let mut runtime = ScriptRuntime::new(dom.document.clone(), "https://example.com/");
    runtime
        .install_import_map(
            r#"{"imports":{"lib":"./mapped.js"}}"#,
            "https://example.com/",
        )
        .unwrap();
    let started = runtime.execute_initial_before_document_completion(&[input], None);
    assert!(started.errors.is_empty(), "{:?}", started.errors);
    let requests = runtime.take_module_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].0, "https://example.com/mapped.js");
    runtime.complete_module_fetch(
        "https://example.com/mapped.js".into(),
        Ok((
            "https://example.com/mapped.js".into(),
            "export const answer = 42;".into(),
        )),
    );
    assert!(runtime.take_module_requests().is_empty());
    for _ in 0..2 {
        let settled = runtime.advance_time(Duration::ZERO, 1);
        assert!(settled.errors.is_empty(), "{:?}", settled.errors);
    }
    assert_eq!(
        dom.elements_named("div").next().unwrap().text_content(),
        "42"
    );
}

#[test]
fn import_meta_resolve_uses_the_module_url_and_document_import_map() {
    let dom = crate::engine::dom::parse_with_scripting(
        "<body><div>pending</div><script type=module></script></body>",
        true,
    );
    let input = ScriptInput {
        node: dom.elements_named("script").next().unwrap(),
        source_url: "https://example.com/app/main.js".into(),
        code: "document.querySelector('div').textContent = import.meta.resolve('lib') + '|' + import.meta.resolve('./near.js');"
            .into(),
        kind: ScriptKind::Module,
        fetch_options: ScriptFetchOptions::for_kind(ScriptKind::Module),
        finish_lifecycle: true,
    };
    let mut runtime = ScriptRuntime::new(dom.document.clone(), "https://example.com/");
    runtime
        .install_import_map(
            r#"{"imports":{"lib":"./mapped.js"}}"#,
            "https://example.com/",
        )
        .unwrap();
    let outcome = runtime.execute_initial(&[input]);
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(
        dom.elements_named("div").next().unwrap().text_content(),
        "https://example.com/mapped.js|https://example.com/app/near.js"
    );
}

#[test]
fn top_level_await_does_not_delay_document_lifecycle() {
    let dom = crate::engine::dom::parse_with_scripting(
        "<body><div>pending</div><script type=module></script></body>",
        true,
    );
    let input = ScriptInput {
        node: dom.elements_named("script").next().unwrap(),
        source_url: "https://example.com/pending.js".into(),
        code: r#"
            const output = document.querySelector('div');
            document.addEventListener('DOMContentLoaded', () => output.textContent += '|ready');
            await new Promise(resolve => setTimeout(resolve, 2000));
            output.textContent += '|module';
        "#
        .into(),
        kind: ScriptKind::Module,
        fetch_options: ScriptFetchOptions::for_kind(ScriptKind::Module),
        finish_lifecycle: true,
    };
    let mut runtime = ScriptRuntime::new(dom.document.clone(), "https://example.com/");

    let initial = runtime.execute_initial(&[input]);
    assert!(initial.errors.is_empty(), "{:?}", initial.errors);
    assert_eq!(initial.executed, 0);
    assert_eq!(
        dom.elements_named("div").next().unwrap().text_content(),
        "pending|ready"
    );

    let settled = runtime.advance_time(Duration::from_millis(500), 8);
    assert!(settled.errors.is_empty(), "{:?}", settled.errors);
    assert_eq!(settled.executed, 1);
    assert_eq!(
        dom.elements_named("div").next().unwrap().text_content(),
        "pending|ready|module"
    );
}

#[test]
fn pending_additional_module_load_is_not_replayed_as_error_on_late_rejection() {
    let dom = crate::engine::dom::parse_with_scripting(
        "<body><script id=module type=module src=/additional.js></script><div>pending</div></body>",
        true,
    );
    let node = dom.elements_named("script").next().unwrap();
    let setup = ScriptInput {
        node: node.clone(),
        source_url: "https://example.com/#setup".into(),
        code: "window.loads = 0; const element = document.getElementById('module'); element.onload = () => document.querySelector('div').textContent = 'loaded-' + (++loads); element.onerror = () => document.querySelector('div').textContent = 'wrong resource error';".into(),
        kind: ScriptKind::Classic,
        fetch_options: ScriptFetchOptions::for_kind(ScriptKind::Classic),
        finish_lifecycle: true,
    };
    let mut runtime = ScriptRuntime::new(dom.document.clone(), "https://example.com/");
    let initial = runtime.execute_initial(&[setup]);
    assert!(initial.errors.is_empty(), "{:?}", initial.errors);

    let module = ScriptInput {
        node,
        source_url: "https://example.com/additional.js".into(),
        code: "await new Promise(resolve => setTimeout(resolve, 250)); throw new Error('late evaluation rejection');".into(),
        kind: ScriptKind::Module,
        fetch_options: ScriptFetchOptions::for_kind(ScriptKind::Module),
        finish_lifecycle: false,
    };
    let started = runtime.execute_additional_with_loader(&[module], None);
    assert!(started.errors.is_empty(), "{:?}", started.errors);
    assert_eq!(started.executed, 0);
    assert_eq!(
        dom.elements_named("div").next().unwrap().text_content(),
        "loaded-1"
    );

    let settled = runtime.advance_time(Duration::from_millis(250), 8);
    assert_eq!(settled.errors.len(), 1, "{:?}", settled.errors);
    assert!(settled.errors[0].contains("late evaluation rejection"));
    assert_eq!(settled.executed, 0);
    assert_eq!(
        dom.elements_named("div").next().unwrap().text_content(),
        "loaded-1"
    );
}

#[test]
fn every_importer_of_a_module_that_threw_reports_its_error() {
    let dom = crate::engine::dom::parse_with_scripting(
        "<body><script type=module></script><script type=module></script></body>",
        true,
    );
    let inputs = dom
        .elements_named("script")
        .enumerate()
        .map(|(index, node)| ScriptInput {
            node,
            source_url: format!("https://example.com/{index}.js"),
            code: "import './core.js'; document.body.textContent = 'ran';".into(),
            kind: ScriptKind::Module,
            fetch_options: ScriptFetchOptions::for_kind(ScriptKind::Module),
            finish_lifecycle: true,
        })
        .collect::<Vec<_>>();
    let mut loader = |_: &str, _: ScriptKind, _: ScriptFetchOptions| {
        Ok("throw new Error('core failed');".to_string())
    };
    let outcome = execute_with_loader(
        dom.document.clone(),
        "https://example.com/",
        &inputs,
        &mut loader,
    );
    assert_eq!(outcome.errors.len(), 2, "{:?}", outcome.errors);
    for error in &outcome.errors {
        assert!(error.contains("core failed"), "{error}");
    }
}
