//! A voice of Windows speaks into memory, and the recogniser of Windows listens to that. Nothing
//! is played, and no microphone is opened.

use super::super::sound::{RATE, WAVE_FORMAT, format};
use super::*;
use std::cell::RefCell;
use windows::Win32::Media::Speech::{ISpStream, ISpVoice, SPF_IS_XML, SpStream, SpVoice};
use windows::Win32::System::Com::{STREAM_SEEK_CUR, STREAM_SEEK_SET};
use windows::Win32::UI::Shell::SHCreateMemStream;

/// Nothing on a computer without a voice.
fn spoken(text: PCWSTR) -> Option<Vec<u8>> {
    let _apartment = Apartment::enter().unwrap();
    unsafe {
        let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL).ok()?;
        let memory = SHCreateMemStream(None)?;
        let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL).ok()?;
        stream
            .SetBaseStream(&memory, &WAVE_FORMAT, &format())
            .unwrap();
        voice.SetOutput(&stream, true).unwrap();
        voice.Speak(text, SPF_IS_XML.0 as u32, None).ok()?;
        let mut length = 0;
        memory.Seek(0, STREAM_SEEK_CUR, Some(&mut length)).unwrap();
        memory.Seek(0, STREAM_SEEK_SET, None).unwrap();
        let mut bytes = vec![0; length as usize];
        memory
            .Read(bytes.as_mut_ptr().cast(), length as u32, None)
            .ok()
            .unwrap();
        Some(bytes)
    }
}

/// Everything that listening to `bytes` tells, or nothing without a recogniser for English.
fn heard_in(bytes: &[u8], alternatives: u8) -> Option<Vec<RecognitionProgress>> {
    let sound = Arc::new(Sound::default());
    assert!(sound.add(RATE, bytes));
    sound.finish();
    let progress = RefCell::new(Vec::new());
    let tell = |step| progress.borrow_mut().push(step);
    listen(&sound, "en-GB", alternatives, || {}, tell).ok()?;
    Some(progress.into_inner())
}

#[test]
fn words_that_windows_speaks_are_words_that_it_understands() {
    let text = w!("Please open the window.<silence msec=\"900\"/> The weather is nice today.");
    let Some(mut bytes) = spoken(text) else {
        return;
    };
    bytes.extend(vec![0; RATE as usize * 2]);
    let Some(progress) = heard_in(&bytes, 3) else {
        return;
    };
    let finals: Vec<_> = progress
        .iter()
        .filter_map(|step| match step {
            RecognitionProgress::Result {
                last: true,
                alternatives,
            } => Some(alternatives),
            _ => None,
        })
        .collect();
    let said: String = finals
        .iter()
        .map(|words| words[0].transcript.to_lowercase() + " ")
        .collect();
    // Voices differ, so the words that matter have to do.
    assert!(
        said.contains("window") && said.contains("weather"),
        "{said}"
    );
    assert!(finals.iter().all(|words| words.len() <= 3));
    assert!(finals.iter().all(|words| words[0].confidence <= 1000));
    assert_eq!(progress.first(), Some(&RecognitionProgress::SoundStart));
    assert!(
        progress
            .iter()
            .any(|step| matches!(step, RecognitionProgress::Result { last: false, .. }))
    );
}

#[test]
fn silence_says_nothing() {
    let Some(progress) = heard_in(&vec![0; RATE as usize * 2], 1) else {
        return;
    };
    assert_eq!(progress, []);
}

#[test]
fn a_language_from_elsewhere_is_better_than_none() {
    let languages = ["de-DE", "en-US", "en-GB"].map(String::from);
    assert_eq!(position(&languages, "en-gb"), Some(2));
    assert_eq!(position(&languages, "en-AU"), Some(1));
    assert_eq!(position(&languages, "de"), Some(0));
    assert_eq!(position(&languages, "fr-FR"), None);
    assert_eq!(position(&languages, ""), None);
}
