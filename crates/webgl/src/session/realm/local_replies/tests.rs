//! Names and fences answered by the caller keep the owner's order and its errors.
use super::*;

fn context() -> (Contexts, u32) {
    let mut contexts = Contexts::default();
    let id = contexts
        .create(2, 2, r#"{"api":"webgl2","antialias":false}"#)
        .unwrap();
    (contexts, id)
}

fn call(contexts: &mut Contexts, id: u32, op: &str, i: &[i64], text: &str) -> Value {
    // The order of the bridge's own encoding, which `json!` would sort.
    let source = format!(r#"{{"op":"{op}","i":{},"f":[],"text":"{text}"}}"#, json!(i));
    contexts.execute(id, &source, None)
}

#[test]
fn new_objects_are_named_without_waiting_and_exist_for_later_commands() {
    let (mut contexts, id) = context();
    for (suffix, bind, target) in [
        ("Buffer", "bindBuffer", Some(gl::ARRAY_BUFFER)),
        ("Texture", "bindTexture", Some(gl::TEXTURE_2D)),
        ("Framebuffer", "bindFramebuffer", Some(gl::FRAMEBUFFER)),
        ("Renderbuffer", "bindRenderbuffer", Some(gl::RENDERBUFFER)),
        ("VertexArray", "bindVertexArray", None),
        ("Sampler", "bindSampler", Some(0)),
    ] {
        let name = call(&mut contexts, id, &format!("create{suffix}"), &[], "");
        let name = name.as_i64().expect("a name");
        assert!(contexts.inflight.is_empty() && !contexts.pending.is_empty());
        let arguments: Vec<_> = target.map(i64::from).into_iter().chain([name]).collect();
        call(&mut contexts, id, bind, &arguments, "");
        assert_eq!(
            call(&mut contexts, id, &format!("is{suffix}"), &[name], ""),
            json!(true),
            "{suffix}"
        );
    }
    assert_eq!(call(&mut contexts, id, "getError", &[], ""), json!(0));
}

#[test]
fn an_invalid_creation_still_asks_the_owner() {
    let (mut contexts, id) = context();
    assert_eq!(
        call(&mut contexts, id, "createShader", &[1], ""),
        Value::Null
    );
    assert_eq!(
        call(&mut contexts, id, "getError", &[], ""),
        json!(gl::INVALID_ENUM)
    );
    assert_eq!(
        call(&mut contexts, id, "fenceSync", &[1, 0], ""),
        Value::Null
    );
    assert_eq!(
        call(&mut contexts, id, "getError", &[], ""),
        json!(gl::INVALID_ENUM)
    );
}

#[test]
fn a_fence_signals_between_tasks_and_never_within_one() {
    let (mut contexts, id) = context();
    let fence = call(&mut contexts, id, "fenceSync", &[CONDITION, 0], "");
    let fence = fence.as_i64().expect("a name");
    // Arrives within the task.
    contexts.fences.arrived(FenceNews {
        signaled: vec![fence as u32],
        refused: Vec::new(),
    });
    assert_eq!(
        call(&mut contexts, id, "getSyncParameter", &[fence, STATUS], ""),
        json!(UNSIGNALED)
    );
    assert_eq!(
        call(&mut contexts, id, "clientWaitSync", &[fence, 1, 0], ""),
        json!(TIMEOUT_EXPIRED)
    );
    contexts.complete_task();
    assert_eq!(
        call(&mut contexts, id, "getSyncParameter", &[fence, STATUS], ""),
        json!(SIGNALED)
    );
    assert_eq!(
        call(&mut contexts, id, "clientWaitSync", &[fence, 0, 0], ""),
        json!(ALREADY_SIGNALED)
    );
    assert_eq!(
        call(&mut contexts, id, "deleteWebGl2Object", &[fence], "Sync"),
        json!(true)
    );
    assert_eq!(
        call(&mut contexts, id, "isSync", &[fence], ""),
        json!(false)
    );
    assert_eq!(call(&mut contexts, id, "getError", &[], ""), json!(0));
}

#[test]
fn the_task_after_a_finish_sees_its_fences_signaled() {
    let (mut contexts, id) = context();
    let fence = call(&mut contexts, id, "fenceSync", &[CONDITION, 0], "");
    call(&mut contexts, id, "finish", &[], "");
    let status = [fence.as_i64().unwrap(), STATUS];
    for expected in [UNSIGNALED, SIGNALED] {
        assert_eq!(
            call(&mut contexts, id, "getSyncParameter", &status, ""),
            json!(expected)
        );
        contexts.complete_task();
    }
}

#[test]
fn a_fence_answers_only_its_own_context() {
    let (mut contexts, first) = context();
    let second = contexts
        .create(2, 2, r#"{"api":"webgl2","antialias":false}"#)
        .unwrap();
    let fence = call(&mut contexts, first, "fenceSync", &[CONDITION, 0], "");
    let fence = fence.as_i64().unwrap();
    assert_eq!(
        call(
            &mut contexts,
            second,
            "getSyncParameter",
            &[fence, STATUS],
            ""
        ),
        Value::Null
    );
    assert_eq!(
        call(&mut contexts, second, "getError", &[], ""),
        json!(gl::INVALID_OPERATION)
    );
    contexts.remove(first);
    assert!(contexts.fences.known.is_empty());
}

#[test]
fn a_refused_fence_is_left_to_the_owner() {
    let mut fences = Fences::default();
    fences.known.insert(5, (1, false));
    fences.known.insert(6, (1, false));
    fences.arrived(FenceNews {
        signaled: vec![6],
        refused: vec![5],
    });
    assert_eq!(fences.signaled(1, 6), Some(false));
    fences.publish();
    assert_eq!(fences.signaled(1, 5), None);
    assert_eq!(fences.signaled(1, 6), Some(true));
}
