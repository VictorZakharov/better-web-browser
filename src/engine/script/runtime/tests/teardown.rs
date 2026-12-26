//! Closing a page and its frames.
use super::fixtures::script_inputs;
use super::{ScriptRuntime, dom};

/// V8 may still be marking its heap when a page closes. It then finishes as it shuts down and
/// reports every collected object that has a weak reference, so none may be freed behind its back.
#[test]
fn closing_a_page_releases_each_document_while_v8_still_exists() {
    let dom = dom::parse_with_scripting(
        "<body><iframe></iframe><p></p><script>window.kept = document.querySelector('p');</script>",
        true,
    );
    let mut runtime = ScriptRuntime::new(dom.document.clone(), "https://example.com/");
    let outcome = runtime.execute_initial(&script_inputs(&dom));
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    let releases = runtime.context.as_mut().unwrap().watch_teardown();
    drop(runtime);
    assert_eq!(*releases.borrow(), [true, true]);
}
