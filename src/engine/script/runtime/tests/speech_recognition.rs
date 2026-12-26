use super::device::{Page, page};
use crate::renderer_protocol::{
    DeviceAction, DeviceErrorName, DeviceEvent, DeviceValue, DocumentId, MediaCaptureAction,
    MediaCaptureError, MediaCaptureEvent, MediaCaptureFrame, MediaCaptureFrameKind,
    MediaCaptureUpdate, RecognitionAction, RecognitionProgress, SpeechAlternative,
};

const FOLLOW: &str = r#"
    const events = [];
    const follow = recognition => {
        for (const type of ['start', 'audiostart', 'soundstart', 'speechstart', 'speechend', 'soundend',
            'audioend', 'nomatch', 'end'])
            recognition.addEventListener(type, () => { events.push(type); show('events', events); });
        recognition.onerror = event => { events.push(event.error); show('events', events); };
        recognition.onresult = event => {
            events.push('result');
            show('result', [event.resultIndex, event.results.length, ...Array.from(event.results, result =>
                (result.isFinal ? '!' : '?') + Array.from(result, words => words.transcript).join('/'))]);
        };
    };"#;

fn listening(script: &str) -> Page {
    page("https://example.com/", &format!("{FOLLOW}{script}"))
}

fn microphone(page: &mut Page, event: MediaCaptureEvent) {
    let request = page.captures.remove(0);
    assert_eq!(
        request.capture,
        Some(MediaCaptureAction::Start {
            camera: false,
            microphone: true,
        })
    );
    page.capture_id = request.request_id;
    let outcome = page
        .runtime
        .deliver_media_capture_update(MediaCaptureUpdate {
            document: DocumentId::new(1).unwrap(),
            request_id: request.request_id,
            event,
        });
    page.absorb(outcome);
}

const GRANTED: MediaCaptureEvent = MediaCaptureEvent::Started {
    camera: false,
    microphone: true,
};

/// Ten milliseconds of stereo sound, whose channels differ.
fn sound(page: &mut Page, sequence: u64) {
    let frame = [100_i16, 300].map(i16::to_le_bytes).concat();
    let outcome = page
        .runtime
        .deliver_media_capture_audio_frame(MediaCaptureFrame {
            document: DocumentId::new(1).unwrap(),
            request_id: page.capture_id,
            track_id: 2,
            kind: MediaCaptureFrameKind::AudioPcm16,
            sequence,
            timestamp_100ns: sequence * 100_000,
            width_or_rate: 48_000,
            height_or_frames: 480,
            stride_or_channels: 2,
            bytes: frame.repeat(480),
        });
    page.absorb(outcome);
}

fn speech(action: DeviceAction) -> RecognitionAction {
    match action {
        DeviceAction::Speech(action) => action,
        action => panic!("{action:?}"),
    }
}

fn progress(page: &mut Page, progress: RecognitionProgress) {
    page.event(DeviceEvent::Speech {
        session: 1,
        progress,
    });
}

fn words(last: bool, transcripts: &[&str]) -> RecognitionProgress {
    RecognitionProgress::Result {
        last,
        alternatives: transcripts
            .iter()
            .map(|transcript| SpeechAlternative {
                transcript: (*transcript).into(),
                confidence: 900,
            })
            .collect(),
    }
}

#[test]
fn a_page_hears_one_phrase_from_the_microphone() {
    let mut page = listening(
        r#"
        const recognition = new webkitSpeechRecognition();
        recognition.lang = 'en-US';
        recognition.interimResults = true;
        recognition.maxAlternatives = 2;
        recognition.grammars = new webkitSpeechGrammarList();
        recognition.grammars.addFromString('#JSGF V1.0;', 1);
        follow(recognition);
        recognition.start();
        try { recognition.start(); } catch (error) { show('twice', error.name); }"#,
    );
    assert_eq!(page.shown("twice").as_deref(), Some("InvalidStateError"));
    microphone(&mut page, GRANTED);
    assert_eq!(page.shown("events"), None);
    assert_eq!(
        speech(page.answer(DeviceValue::Done)),
        RecognitionAction::Start {
            session: 1,
            language: "en-US".into(),
            alternatives: 2,
        }
    );
    for sequence in 1..=10 {
        sound(&mut page, sequence);
    }
    let RecognitionAction::Audio { rate, samples, .. } = speech(page.answer(DeviceValue::Done))
    else {
        panic!("no sound");
    };
    // A tenth of a second, whose channels have become one.
    assert_eq!((rate, samples.0.len()), (48_000, 9_600));
    assert_eq!(samples.0[..2], 200_i16.to_le_bytes());

    progress(&mut page, RecognitionProgress::SoundStart);
    progress(&mut page, RecognitionProgress::SpeechStart);
    progress(&mut page, words(false, &["open"]));
    assert_eq!(page.shown("result").as_deref(), Some("0,1,?open"));
    progress(&mut page, RecognitionProgress::SpeechEnd);
    progress(&mut page, words(true, &["open it", "open at"]));
    assert_eq!(
        page.shown("result").as_deref(),
        Some("0,1,!open it/open at")
    );
    // That was the phrase, so nothing more is sent, and the microphone is let go.
    assert_eq!(
        speech(page.answer(DeviceValue::Done)),
        RecognitionAction::Finish { session: 1 }
    );
    sound(&mut page, 11);
    assert!(page.actions.is_empty());
    progress(&mut page, RecognitionProgress::Ended);
    assert_eq!(
        page.shown("events").as_deref(),
        Some(
            "start,audiostart,soundstart,speechstart,result,speechend,result,soundend,audioend,end"
        )
    );
    assert_eq!(
        page.captures.pop().and_then(|action| action.capture),
        Some(MediaCaptureAction::Stop { track_id: 2 })
    );
}

#[test]
fn a_dictation_goes_on_until_the_page_stops_it() {
    let mut page = listening(
        r#"
        const recognition = globalThis.recognition = new SpeechRecognition();
        recognition.continuous = true;
        follow(recognition);
        recognition.onnomatch = () => setTimeout(() => recognition.stop());
        recognition.start();"#,
    );
    microphone(&mut page, GRANTED);
    page.answer(DeviceValue::Done);
    progress(&mut page, words(false, &["a guess nobody asked for"]));
    progress(&mut page, words(true, &["one"]));
    progress(&mut page, words(true, &["two"]));
    assert_eq!(page.shown("result").as_deref(), Some("1,2,!one,!two"));
    assert!(page.actions.is_empty());
    progress(&mut page, RecognitionProgress::Ended);
    assert_eq!(
        page.shown("events").as_deref(),
        Some("start,audiostart,result,result,audioend,end")
    );
}

#[test]
fn refusals_have_their_names() {
    let start =
        "const recognition = new SpeechRecognition(); follow(recognition); recognition.start();";
    let mut denied = listening(start);
    microphone(
        &mut denied,
        MediaCaptureEvent::Error(MediaCaptureError::NotAllowed),
    );
    assert_eq!(denied.shown("events").as_deref(), Some("not-allowed,end"));

    let mut foreign = listening(start);
    microphone(&mut foreign, GRANTED);
    foreign.refuse(DeviceErrorName::NotSupported);
    assert_eq!(
        foreign.shown("events").as_deref(),
        Some("language-not-supported,end")
    );

    let mut silent = listening(start);
    microphone(&mut silent, GRANTED);
    silent.answer(DeviceValue::Done);
    progress(&mut silent, RecognitionProgress::NoSpeech);
    assert_eq!(
        speech(silent.answer(DeviceValue::Done)),
        RecognitionAction::Finish { session: 1 }
    );
    progress(&mut silent, RecognitionProgress::Ended);
    assert_eq!(
        silent.shown("events").as_deref(),
        Some("start,audiostart,audioend,no-speech,end")
    );
}

#[test]
fn giving_up_while_the_user_is_asked_opens_no_microphone_for_long() {
    let mut page = listening(
        "const recognition = new SpeechRecognition(); follow(recognition); recognition.start(); recognition.abort();",
    );
    assert_eq!(page.shown("events").as_deref(), Some("aborted,end"));
    microphone(&mut page, GRANTED);
    assert_eq!(
        page.captures.pop().and_then(|action| action.capture),
        Some(MediaCaptureAction::Stop { track_id: 2 })
    );
    assert_eq!(
        speech(page.answer(DeviceValue::Done)),
        RecognitionAction::Abort { session: 1 }
    );
    assert!(page.actions.is_empty(), "nothing was started");
}

#[test]
fn a_page_can_ask_which_languages_work() {
    let mut page = listening(
        r#"
        show('both', await SpeechRecognition.available({langs: ['en-GB', 'en-US']}));
        show('one', await SpeechRecognition.available({langs: ['en-US', 'fr-FR'], processLocally: true}));
        show('install', await SpeechRecognition.install({langs: ['fr-FR']}));
        show('missing', await failure(SpeechRecognition.available({})));
        show('made', typeof SpeechRecognitionResult === 'function' && (() => {
            try { new SpeechRecognitionResult(); } catch (error) { return error.name; }
        })());"#,
    );
    assert_eq!(
        speech(page.answer(DeviceValue::Languages(vec!["en-US".into()]))),
        RecognitionAction::Languages
    );
    assert_eq!(page.shown("both").as_deref(), Some("available"));
    assert_eq!(page.shown("one").as_deref(), Some("unavailable"));
    assert_eq!(page.shown("install").as_deref(), Some("false"));
    assert_eq!(page.shown("missing").as_deref(), Some("TypeError"));
    assert_eq!(page.shown("made").as_deref(), Some("TypeError"));
}

#[test]
fn a_plain_http_page_has_no_recogniser() {
    let page = page(
        "http://example.com/",
        "show('names', [typeof SpeechRecognition, typeof webkitSpeechRecognition]);",
    );
    assert_eq!(page.shown("names").as_deref(), Some("undefined,undefined"));
}
