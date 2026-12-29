use super::*;
use std::sync::mpsc;

#[test]
fn bounded_wait_reports_progress_until_the_worker_replies() {
    let (sender, incoming) = mpsc::sync_channel(1);
    let worker = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(350));
        sender
            .send(Ok(WorkerMediaMessage::Pong(9)))
            .expect("deliver delayed media response");
    });
    let mut progress = 0;
    let response =
        receive_from_with_progress(&incoming, "test delay", 0, Duration::from_secs(1), || {
            progress += 1;
            Ok(())
        })
        .expect("receive delayed media response");
    assert_eq!(response, WorkerMediaMessage::Pong(9));
    assert!(progress >= 2, "wait did not report bounded progress");
    worker.join().expect("join delayed media worker");
}

#[test]
fn media_command_wait_still_times_out_without_a_worker_response() {
    let (_sender, incoming) = mpsc::sync_channel(1);
    let error = receive_from_with_progress(
        &incoming,
        "unanswered decode",
        0,
        Duration::from_millis(20),
        || Ok(()),
    )
    .expect_err("a missing media response must respect the command deadline");
    assert!(error.contains("timed out"), "unexpected error: {error}");
}

#[test]
fn a_late_answer_is_not_taken_for_the_one_to_the_next_request() {
    let failed = |request_id| WorkerMediaMessage::DecodeFailed {
        request_id,
        error: String::new(),
    };
    let (sender, incoming) = mpsc::sync_channel(4);
    for request in [4, 5, 4, 5] {
        sender.send(Ok(failed(request))).unwrap();
    }
    let timeout = Duration::from_secs(1);
    let with_progress =
        receive_from_with_progress(&incoming, "decode", 5, timeout, || Ok(())).unwrap();
    assert_eq!(with_progress, failed(5));
    assert_eq!(
        receive_from(&incoming, "decode", 5, timeout).unwrap(),
        failed(5)
    );
}
