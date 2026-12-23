use super::*;
use std::time::Instant;

/// The operation comes first, as the bindings write it.
fn text(contexts: &mut Contexts, id: u32, op: &str, i: &[i64], text: &str) -> Value {
    let command = format!(r#"{{"op":"{op}","i":{},"text":{}}}"#, json!(i), json!(text));
    contexts.execute(id, &command, None)
}

fn started(contexts: &mut Contexts, fragment: &str) -> (u32, i64) {
    let id = contexts.create(1, 1, r#"{"api":"webgl2"}"#).unwrap();
    text(
        contexts,
        id,
        "enableExtension",
        &[],
        "KHR_parallel_shader_compile",
    );
    let program = text(contexts, id, "createProgram", &[], "")
        .as_i64()
        .unwrap();
    for (kind, body) in [
        (gl::VERTEX_SHADER, "void main(){gl_Position=vec4(0.);}"),
        (gl::FRAGMENT_SHADER, fragment),
    ] {
        let shader = text(contexts, id, "createShader", &[kind as i64], "")
            .as_i64()
            .unwrap();
        let source = format!("#version 300 es\nprecision highp float;{body}");
        text(contexts, id, "shaderSource", &[shader], &source);
        text(contexts, id, "compileShader", &[shader], "");
        text(contexts, id, "attachShader", &[program, shader], "");
    }
    text(contexts, id, "linkProgram", &[program], "");
    (id, program)
}

const FRAGMENT: &str = "out vec4 c;void main(){c=vec4(1.);}";

fn poll(contexts: &mut Contexts, id: u32, program: i64, build: i64) -> Value {
    let query = [program, COMPLETION_STATUS, build];
    text(contexts, id, "getProgramParameter", &query, "")
}

fn finish(contexts: &mut Contexts, id: u32, program: i64, build: i64) -> Value {
    let started = Instant::now();
    loop {
        let answer = poll(contexts, id, program, build);
        if answer != json!(false) || started.elapsed() > Duration::from_secs(20) {
            return answer;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_poll_never_waits_for_the_owner_and_completion_arrives() {
    let mut contexts = Contexts::default();
    let (id, program) = started(&mut contexts, FRAGMENT);
    // Work the owner has to finish before it can read the question.
    submit(Operation::NativeTest(|| {
        std::thread::sleep(Duration::from_millis(400))
    }))
    .unwrap();
    let asked = Instant::now();
    assert_eq!(poll(&mut contexts, id, program, 1), json!(false));
    assert_eq!(poll(&mut contexts, id, program, 1), json!(false));
    assert!(asked.elapsed() < Duration::from_millis(200));
    assert_eq!(finish(&mut contexts, id, program, 1), json!(true));
    // The program is usable and the polls left no error and no question behind.
    let status = text(
        &mut contexts,
        id,
        "getProgramParameter",
        &[program, gl::LINK_STATUS as i64],
        "",
    );
    assert_eq!(status, json!(true));
    assert_eq!(text(&mut contexts, id, "getError", &[], ""), json!(0));
    assert!(contexts.polls.asked.is_empty());
}

#[test]
fn an_answer_about_an_earlier_build_is_not_used() {
    let mut contexts = Contexts::default();
    let (id, program) = started(&mut contexts, FRAGMENT);
    assert_eq!(poll(&mut contexts, id, program, 1), json!(false));
    // The owner has answered by the time this returns.
    text(
        &mut contexts,
        id,
        "getProgramParameter",
        &[program, gl::LINK_STATUS as i64],
        "",
    );
    text(&mut contexts, id, "linkProgram", &[program], "");
    assert_eq!(poll(&mut contexts, id, program, 2), json!(false));
    assert_eq!(finish(&mut contexts, id, program, 2), json!(true));
}

#[test]
fn abandoned_questions_do_not_retire_their_context() {
    let mut contexts = Contexts::default();
    let (id, program) = started(&mut contexts, FRAGMENT);
    assert_eq!(poll(&mut contexts, id, program, 1), json!(false));
    contexts.polls.clear();
    assert_eq!(text(&mut contexts, id, "getError", &[], ""), json!(0));
    assert_eq!(finish(&mut contexts, id, program, 1), json!(true));
    // A wrong name is still an error, only a later one.
    assert_eq!(poll(&mut contexts, id, 999_999_999, 1), json!(false));
    assert_eq!(finish(&mut contexts, id, 999_999_999, 1), Value::Null);
    assert_ne!(text(&mut contexts, id, "getError", &[], ""), json!(0));
    contexts.remove(id);
    assert!(contexts.polls.asked.is_empty());
}
