use super::*;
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
