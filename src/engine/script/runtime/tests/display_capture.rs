use super::*;
use crate::engine::script::{ScriptOutcome, UserInputEvent, UserInputModifiers};
use crate::renderer_protocol::{
    DocumentId, MediaCaptureAction, MediaCaptureError, MediaCaptureEvent, MediaCaptureUpdate,
};

struct Page {
    dom: dom::Dom,
    runtime: ScriptRuntime,
}

impl Page {
    fn load(script: &str) -> (Self, ScriptOutcome) {
        let html = format!("<body><button>Share</button><script>{script}</script></body>");
        let dom = dom::parse_with_scripting(&html, true);
        let mut runtime = ScriptRuntime::new(dom.document.clone(), "https://example.com/");
        let initial = runtime.execute_initial(&script_inputs(&dom));
        assert!(initial.errors.is_empty(), "{:?}", initial.errors);
        (Self { dom, runtime }, initial)
    }

    fn click(&mut self) -> ScriptOutcome {
        let clicked = self.runtime.dispatch_user_input(UserInputEvent::Pointer {
            target: self.dom.elements_named("button").next(),
            phase: "activate",
            button: 0,
            buttons: 0,
            x: 1.0,
            y: 1.0,
            activate: true,
            modifiers: UserInputModifiers::default(),
        });
        assert!(clicked.outcome.errors.is_empty());
        clicked.outcome
    }

    fn update(&mut self, request_id: u64, event: MediaCaptureEvent) -> ScriptOutcome {
        let outcome = self
            .runtime
            .deliver_media_capture_update(MediaCaptureUpdate {
                document: DocumentId::new(1).unwrap(),
                request_id,
                event,
            });
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        outcome
    }

    fn attribute(&self, name: &str) -> Option<String> {
        self.dom.elements_named("body").next().unwrap().attr(name)
    }
}

const SHARE: &str = r#"
    const note = (name, value) => document.body.setAttribute('data-' + name, String(value));
    document.querySelector('button').onclick = () =>
        navigator.mediaDevices.getDisplayMedia({audio: true}).then(stream => {
            const [track] = stream.getTracks();
            globalThis.shared = stream;
            track.onended = event => note('ended', event.isTrusted + ':' + stream.active);
            note('stream', [stream.getTracks().length, track.kind, track.getSettings().cursor].join());
        }, error => note('stream', error.name));
"#;

#[test]
fn a_click_shares_a_screen_until_the_user_stops_it() {
    let (mut page, _) = Page::load(SHARE);
    let clicked = page.click();
    let request = &clicked.media_device_actions[0];
    assert_eq!(request.capture, Some(MediaCaptureAction::StartDisplay));
    let id = request.request_id;
    page.update(
        id,
        MediaCaptureEvent::Started {
            camera: true,
            microphone: false,
        },
    );
    assert_eq!(
        page.attribute("data-stream").as_deref(),
        Some("1,video,always")
    );
    page.update(id, MediaCaptureEvent::Ended);
    assert_eq!(page.attribute("data-ended").as_deref(), Some("true:false"));
}

#[test]
fn a_dismissed_picker_rejects_the_request() {
    let (mut page, _) = Page::load(SHARE);
    let id = page.click().media_device_actions[0].request_id;
    page.update(id, MediaCaptureEvent::Error(MediaCaptureError::NotAllowed));
    assert_eq!(
        page.attribute("data-stream").as_deref(),
        Some("NotAllowedError")
    );
}

#[test]
fn sharing_needs_a_gesture_and_only_takes_preferences() {
    let (page, initial) = Page::load(
        r#"const attempts = [undefined, {video: false}, {video: {width: {min: 9}}},
            {video: {width: {exact: 9}}}, {audio: {advanced: []}}, 3];
        Promise.all(attempts.map(options => navigator.mediaDevices.getDisplayMedia(options)
            .then(() => 'shared', error => error.name)))
            .then(names => document.body.setAttribute('data-names', names.join()));"#,
    );
    assert!(initial.media_device_actions.is_empty());
    assert_eq!(
        page.attribute("data-names").as_deref(),
        Some("InvalidStateError,TypeError,TypeError,TypeError,TypeError,TypeError")
    );
}
