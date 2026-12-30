use super::*;
use crate::renderer_protocol::{DocumentInput, FetchResponseEnd, ScrollInput};
use std::sync::mpsc;

/// An inbox that reads what the returned sender sends, and tells how much it has read.
fn inbox() -> (Inbox, mpsc::Sender<u64>, mpsc::Receiver<u64>) {
    let (sender, receiver) = mpsc::channel::<u64>();
    let (read, reads) = mpsc::channel();
    let inbox = Inbox::new(move || {
        let token = receiver
            .recv()
            .map_err(|_| ProtocolError::InvalidPayload("closed"))?;
        let _ = read.send(token);
        Ok(BrowserMessage::Ping(token))
    })
    .unwrap();
    (inbox, sender, reads)
}

fn token(work: Work) -> Option<u64> {
    match work {
        Work::Message(message) => match *message {
            BrowserMessage::Ping(token) => Some(token),
            _ => panic!("unexpected message"),
        },
        Work::Answer => None,
    }
}

#[test]
fn an_answer_wakes_a_page_that_waits_for_the_browser() {
    let (inbox, _sender, _reads) = inbox();
    let signal = inbox.signal();
    let waiting = std::thread::spawn(move || token(inbox.next().unwrap()));
    signal.notify();
    assert_eq!(waiting.join().unwrap(), None);
}

#[test]
fn browser_messages_go_before_answers_and_answers_count_once() {
    let (inbox, sender, reads) = inbox();
    inbox.signal().notify();
    inbox.signal().notify();
    sender.send(1).unwrap();
    reads.recv().unwrap();
    while !inbox.has_message() {
        std::thread::yield_now();
    }
    assert_eq!(token(inbox.next().unwrap()), Some(1));
    assert_eq!(token(inbox.next().unwrap()), None);
    // Both signals were one answer, so the next work is the next message.
    sender.send(2).unwrap();
    assert_eq!(token(inbox.next().unwrap()), Some(2));
}

#[test]
fn waiting_for_a_message_keeps_the_answer() {
    let (inbox, sender, _reads) = inbox();
    inbox.signal().notify();
    sender.send(7).unwrap();
    assert!(matches!(
        inbox.next_message().unwrap(),
        BrowserMessage::Ping(7)
    ));
    assert_eq!(token(inbox.next().unwrap()), None);
}

#[test]
fn a_busy_page_leaves_messages_in_the_pipe_and_reads_them_in_order() {
    let (inbox, sender, reads) = inbox();
    for token in 0..20 {
        sender.send(token).unwrap();
    }
    reads.recv().unwrap();
    assert!(
        reads
            .recv_timeout(std::time::Duration::from_millis(50))
            .is_err()
    );
    for expected in 0..20 {
        assert_eq!(token(inbox.next().unwrap()), Some(expected));
    }
    // The end of the pipe arrives after everything in it.
    drop(sender);
    assert!(inbox.next().is_err());
}

fn chunk(offset: usize, bytes: usize) -> BrowserMessage {
    BrowserMessage::FetchResponseChunk(TransferChunk {
        transfer_id: 1,
        offset: offset as u32,
        bytes: vec![0; bytes],
    })
}

fn end(request_id: u64) -> BrowserMessage {
    BrowserMessage::FetchResponseEnd(FetchResponseEnd {
        request_id,
        total_length: 1,
    })
}

/// Reads `messages` and then waits, as at a pipe with nothing in it.
fn inbox_with(messages: Vec<BrowserMessage>) -> Inbox {
    let mut messages = messages.into_iter();
    let (start, started) = mpsc::channel::<()>();
    let inbox = Inbox::new(move || match messages.next() {
        Some(message) => {
            let _ = started.recv();
            Ok(message)
        }
        None => loop {
            std::thread::park();
        },
    })
    .unwrap();
    inbox.expect_fetch(1);
    // The messages come once the request is known.
    drop(start);
    inbox
}

/// How many messages wait, once there are at least `expected`.
fn queued(inbox: &Inbox, expected: usize) -> usize {
    while inbox.0.lock().messages.len() < expected {
        std::thread::yield_now();
    }
    // Reading one too many would show by now.
    std::thread::sleep(Duration::from_millis(20));
    inbox.0.lock().messages.len()
}

#[test]
fn response_data_is_read_while_the_page_works() {
    let mut messages = (0..5).map(|index| chunk(index, 1)).collect::<Vec<_>>();
    messages.extend([BrowserMessage::Ping(1), chunk(5, 1), chunk(6, 1)]);
    let inbox = inbox_with(messages);
    // Nothing is read after a message that is not response data.
    assert_eq!(queued(&inbox, 6), 6);
    for expected in 0..5 {
        assert!(matches!(
            inbox.next_message().unwrap(),
            BrowserMessage::FetchResponseChunk(chunk) if chunk.offset == expected
        ));
    }
    assert_eq!(token(inbox.next().unwrap()), Some(1));
    assert_eq!(queued(&inbox, 2), 2);
}

#[test]
fn response_data_read_ahead_is_limited() {
    const BYTES: usize = 64 * 1024;
    let inbox = inbox_with((0..100).map(|index| chunk(index, BYTES)).collect());
    let limit = MAX_READ_AHEAD_BYTES.div_ceil(BYTES + MESSAGE_OVERHEAD_BYTES);
    assert_eq!(queued(&inbox, limit), limit);
    inbox.next_message().unwrap();
    assert_eq!(queued(&inbox, limit), limit);
}

#[test]
fn input_goes_before_response_data() {
    let input = BrowserMessage::Input(DocumentInput::Scroll(ScrollInput {
        document: DocumentId::new(1).unwrap(),
        sequence: 1,
        x: 0.0,
        y: 0.0,
    }));
    let inbox = inbox_with(vec![chunk(0, 1), chunk(1, 1), input]);
    assert_eq!(queued(&inbox, 3), 3);
    assert!(matches!(
        inbox.next_message().unwrap(),
        BrowserMessage::Input(_)
    ));
}

#[test]
fn only_what_scripts_fetch_is_read_ahead() {
    // The second request is for an image or a stylesheet. The first one is unknown once it is over.
    let inbox = inbox_with(vec![chunk(0, 1), end(1), end(2), end(1), end(2)]);
    assert_eq!(queued(&inbox, 3), 3);
    for (left, expected) in [
        (2, None),
        (1, Some(1)),
        (1, Some(2)),
        (1, Some(1)),
        (0, Some(2)),
    ] {
        match inbox.next_message().unwrap() {
            BrowserMessage::FetchResponseEnd(end) => assert_eq!(Some(end.request_id), expected),
            _ => assert_eq!(expected, None),
        }
        assert_eq!(queued(&inbox, left), left);
    }
}
