use super::*;
use crate::windows_app::capture::CaptureKinds;
use better_web_browser::fetch::{Origin, RequestClient};
use better_web_browser::renderer_protocol::DocumentId;

fn context(tab: TabId, request_id: u64, url: &str) -> CaptureContext {
    CaptureContext {
        key: CaptureKey {
            tab,
            document: DocumentId::new(1).unwrap(),
            renderer_session: 5,
            client_id: 0,
            request_id,
        },
        client: RequestClient::default(),
        origin: Origin::parse(url).unwrap(),
        kinds: CaptureKinds {
            camera: true,
            microphone: false,
        },
    }
}

fn frame(sequence: u64) -> Frame {
    Frame {
        sequence,
        timestamp_100ns: 7,
        width: 2,
        height: 2,
        nv12: vec![0; 6],
    }
}

fn begin(
    captures: &mut DisplayCaptures,
    context: &CaptureContext,
) -> Result<Arc<Shared>, MediaCaptureError> {
    captures.begin(context.clone(), true, TabMessageRouter::default())
}

#[test]
fn sharing_needs_a_secure_page_in_front_and_one_picker_at_a_time() {
    let tab = TabId::allocate();
    let mut captures = DisplayCaptures::default();
    let page = context(tab, 1, "https://a.example/");
    let insecure = context(tab, 2, "http://a.example/");
    assert!(
        captures
            .begin(page.clone(), false, TabMessageRouter::default())
            .is_err()
    );
    assert!(begin(&mut captures, &insecure).is_err());
    let shared = begin(&mut captures, &page).unwrap();
    let second = context(tab, 3, "https://a.example/");
    assert_eq!(
        begin(&mut captures, &second).err(),
        Some(MediaCaptureError::NotReadable)
    );
    shared.report(Status::Started);
    assert_eq!(captures.take().len(), 1);
    assert!(begin(&mut captures, &second).is_ok());
}

#[test]
fn a_slow_page_gets_only_the_newest_picture_after_the_start() {
    let mut captures = DisplayCaptures::default();
    let page = context(TabId::allocate(), 1, "https://a.example/");
    let shared = begin(&mut captures, &page).unwrap();
    shared.report(Status::Started);
    shared.publish(frame(1));
    shared.publish(frame(2));
    let updates = captures.take();
    assert_eq!(updates[0].1, [Status::Started]);
    let newest = updates[0].2.clone().unwrap();
    assert_eq!(newest.sequence, 2);
    message(page.key, newest).validate().unwrap();
    assert!(captures.take().is_empty());
}

#[test]
fn a_shared_screen_ends_with_its_tab_its_page_or_its_window() {
    let (tab, other) = (TabId::allocate(), TabId::allocate());
    let mut captures = DisplayCaptures::default();
    let page = context(tab, 1, "https://a.example/");
    let start = |captures: &mut DisplayCaptures, context: &CaptureContext| {
        let shared = begin(captures, context).unwrap();
        shared.report(Status::Started);
        captures.take();
        shared
    };
    let shared = start(&mut captures, &page);
    captures.retire_tab(other);
    assert!(!captures.stop(page.key, &Origin::parse("https://b.example/").unwrap()));
    assert_eq!(captures.0.len(), 1);
    assert!(captures.stop(page.key, &page.origin));
    shared.publish(frame(1));
    assert_eq!(shared.take(), (Vec::new(), None));

    start(&mut captures, &page);
    captures.retire_tab(tab);
    assert!(captures.0.is_empty());

    let shared = start(&mut captures, &page);
    shared.report(Status::Ended);
    assert_eq!(captures.take()[0].1, [Status::Ended]);
    assert!(captures.0.is_empty());
}

#[test]
fn a_dismissed_picker_refuses_the_request() {
    let mut captures = DisplayCaptures::default();
    let page = context(TabId::allocate(), 1, "https://a.example/");
    let shared = begin(&mut captures, &page).unwrap();
    shared.report(Status::Failed(MediaCaptureError::NotAllowed));
    assert_eq!(
        event(captures.take()[0].1[0]),
        MediaCaptureEvent::Error(MediaCaptureError::NotAllowed)
    );
    assert!(begin(&mut captures, &page).is_ok());
}
