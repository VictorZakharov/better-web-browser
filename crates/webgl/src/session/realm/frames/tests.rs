//! A page runs ahead of its frames by one, and every frame still arrives.
use super::*;

fn context() -> (Contexts, u32) {
    let mut contexts = Contexts::default();
    let id = contexts
        .create(4, 4, r#"{"api":"webgl2","antialias":false}"#)
        .unwrap();
    (contexts, id)
}

fn draw(contexts: &mut Contexts, id: u32) {
    contexts.execute(
        id,
        r#"{"op":"clearColor","i":[],"f":[1,0,0,1],"text":""}"#,
        None,
    );
    contexts.execute(id, r#"{"op":"clear","i":[16384],"f":[],"text":""}"#, None);
}

/// Ask until nothing is pending, as the page's polls do. Returns the newest frame's key.
fn settle(contexts: &mut Contexts, id: u32) -> Option<(u64, u64)> {
    let mut newest = None;
    for _ in 0..2_000 {
        let frame = contexts.gpu_frame(id, false).unwrap();
        newest = frame
            .frame
            .map(|frame| (frame.surface, frame.key))
            .or(newest);
        if !frame.pending {
            return newest;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("a frame stayed pending");
}

#[test]
fn no_frame_is_waited_for_and_the_last_one_arrives() {
    let (mut contexts, id) = context();
    draw(&mut contexts, id);
    // Sharing is not known to work yet, so nothing is submitted.
    submit(Operation::NativeTest(|| {
        std::thread::sleep(Duration::from_millis(300))
    }))
    .unwrap();
    let asked = std::time::Instant::now();
    for _ in 0..3 {
        let first = contexts.gpu_frame(id, true).unwrap();
        assert!(first.supported && first.pending && !first.submitted);
        assert_eq!(contexts.waiting_frames(id), 1);
    }
    assert!(asked.elapsed() < Duration::from_millis(200));
    let shown = settle(&mut contexts, id).expect("a first frame");
    for _ in 0..8 {
        draw(&mut contexts, id);
        let frame = contexts.gpu_frame(id, true).unwrap();
        assert!(frame.supported && frame.submitted && frame.pending);
        assert_eq!(contexts.waiting_frames(id), 1);
    }
    assert_ne!(settle(&mut contexts, id).expect("a last frame"), shown);
    assert_eq!(contexts.waiting_frames(id), 0);
}

#[test]
fn a_published_buffer_is_cleared_before_the_next_commands() {
    let (mut contexts, id) = context();
    draw(&mut contexts, id);
    contexts.gpu_frame(id, true).unwrap();
    let clear = contexts.snapshot(id).unwrap().2;
    assert!(clear.iter().all(|&byte| byte == 0));
    assert_eq!(contexts.execute(id, r#"{"op":"getError"}"#, None), json!(0));
}

#[test]
fn a_bitmap_of_the_context_drops_replies_of_earlier_frames() {
    let (mut contexts, id) = context();
    draw(&mut contexts, id);
    contexts.gpu_frame(id, true).unwrap();
    draw(&mut contexts, id);
    contexts.gpu_frame(id, true).unwrap();
    contexts.canvas_snapshot(id).unwrap();
    assert!(contexts.frames.replies.is_empty() && contexts.inflight.is_empty());
    contexts.remove(id);
    assert!(contexts.gpu_frame(id, true).is_err());
    assert_eq!(contexts.waiting_frames(id), 0);
}
