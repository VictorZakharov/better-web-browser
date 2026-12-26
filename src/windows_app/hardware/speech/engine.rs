//! SAPI 5, the desktop recogniser of Windows, fed from memory instead of from a microphone.
//! https://learn.microsoft.com/en-us/previous-versions/windows/desktop/ee413589(v=vs.85)

use super::super::Failure;
use super::sound::{Sound, SoundStream};
use crate::windows_app::speech_synthesis::sapi::{Apartment, language_tag, owned_wide_string};
use better_web_browser::renderer_protocol::{
    DeviceErrorName, RecognitionProgress, SpeechAlternative,
};
use std::sync::Arc;
use windows::Win32::Media::Speech::{
    ISpObjectToken, ISpObjectTokenCategory, ISpPhrase, ISpPhraseAlt, ISpRecoContext, ISpRecoResult,
    ISpRecognizer, ISpStreamFormat, SPCAT_RECOGNIZERS, SPEI_END_SR_STREAM, SPEI_FALSE_RECOGNITION,
    SPEI_HYPOTHESIS, SPEI_PHRASE_START, SPEI_RECOGNITION, SPEI_RESERVED1, SPEI_RESERVED2,
    SPEI_SOUND_END, SPEI_SOUND_START, SPET_LPARAM_IS_OBJECT, SPEVENT, SPEVENTENUM, SPLO_STATIC,
    SPRS_ACTIVE, SpInprocRecognizer, SpObjectTokenCategory,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::core::{Interface, PCWSTR, PWSTR, w};

/// For how long nobody may speak.
const PATIENCE_SECONDS: u64 = 8;
const MAX_TRANSCRIPT_BYTES: usize = 8 * 1024;
/// SP_GETWHOLEPHRASE of the Windows SDK.
const WHOLE_PHRASE: u32 = u32::MAX;
const INTEREST: [SPEVENTENUM; 7] = [
    SPEI_END_SR_STREAM,
    SPEI_SOUND_START,
    SPEI_SOUND_END,
    SPEI_PHRASE_START,
    SPEI_HYPOTHESIS,
    SPEI_RECOGNITION,
    SPEI_FALSE_RECOGNITION,
];

fn unavailable(error: impl std::fmt::Display) -> Failure {
    Failure::new(
        DeviceErrorName::InvalidState,
        format!("Windows cannot recognise speech: {error}"),
    )
}

/// The installed languages, without those that name no recogniser.
pub(super) fn languages() -> Result<Vec<String>, Failure> {
    let _apartment = Apartment::enter().map_err(unavailable)?;
    let recognisers = recognisers().map_err(unavailable)?;
    Ok(recognisers.into_iter().map(|(tag, _)| tag).collect())
}

fn recognisers() -> windows::core::Result<Vec<(String, ISpObjectToken)>> {
    unsafe {
        let category: ISpObjectTokenCategory =
            CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL)?;
        category.SetId(SPCAT_RECOGNIZERS, false)?;
        let tokens = category.EnumTokens(PCWSTR::null(), PCWSTR::null())?;
        let mut count = 0;
        tokens.GetCount(&mut count)?;
        let mut found = Vec::new();
        for index in 0..count.min(64) {
            let token = tokens.Item(index)?;
            let language = token
                .OpenKey(w!("Attributes"))
                .and_then(|attributes| attributes.GetStringValue(w!("Language")))
                .ok()
                .and_then(|value| language_tag(&owned_wide_string(value)));
            if let Some(language) = language {
                found.push((language, token));
            }
        }
        Ok(found)
    }
}

/// The recogniser of the very language, or else of the same one from elsewhere.
fn position(languages: &[String], wanted: &str) -> Option<usize> {
    let primary = |tag: &str| tag.split('-').next().unwrap_or_default().to_lowercase();
    languages
        .iter()
        .position(|language| language.eq_ignore_ascii_case(wanted))
        .or_else(|| {
            languages
                .iter()
                .position(|language| primary(language) == primary(wanted))
        })
}

/// Listens until the sound ends. `started` is called once words can come.
pub(super) fn listen(
    sound: &Arc<Sound>,
    language: &str,
    alternatives: u8,
    started: impl FnOnce(),
    tell: impl Fn(RecognitionProgress),
) -> Result<(), Failure> {
    // Every object below has to go before its apartment.
    let _apartment = Apartment::enter().map_err(unavailable)?;
    let mut recognisers = recognisers().map_err(unavailable)?;
    let tags: Vec<_> = recognisers.iter().map(|(tag, _)| tag.clone()).collect();
    let token = position(&tags, language)
        .map(|index| recognisers.swap_remove(index).1)
        .ok_or_else(|| {
            Failure::new(
                DeviceErrorName::NotSupported,
                format!("Windows has no speech recognition for '{language}' installed."),
            )
        })?;
    let listener = Listener::open(&token, sound, alternatives).map_err(unavailable)?;
    started();
    // It has begun, so whatever goes wrong now is an end and no refusal.
    let _ = listener.run(sound, &tell);
    Ok(())
}

struct Listener {
    context: ISpRecoContext,
    /// Holds the dictation that makes the recogniser listen.
    _grammar: windows::Win32::Media::Speech::ISpRecoGrammar,
    _recogniser: ISpRecognizer,
    alternatives: u8,
}

impl Listener {
    fn open(
        token: &ISpObjectToken,
        sound: &Arc<Sound>,
        alternatives: u8,
    ) -> windows::core::Result<Self> {
        unsafe {
            let recogniser: ISpRecognizer =
                CoCreateInstance(&SpInprocRecognizer, None, CLSCTX_ALL)?;
            recogniser.SetRecognizer(token)?;
            // What a page plays must not teach the recogniser of this user anything.
            recogniser.SetPropertyNum(w!("AdaptationOn"), 0)?;
            let stream: ISpStreamFormat = SoundStream(sound.clone()).into();
            recogniser.SetInput(&stream, false)?;
            let context = recogniser.CreateRecoContext()?;
            context.SetNotifyWin32Event()?;
            // The two reserved bits are SPFEI_FLAGCHECK, which every set of events must have.
            let interest = INTEREST
                .iter()
                .chain(&[SPEI_RESERVED1, SPEI_RESERVED2])
                .fold(0, |events, event| events | 1_u64 << event.0);
            context.SetInterest(interest, interest)?;
            context.SetMaxAlternates(u32::from(alternatives))?;
            let grammar = context.CreateGrammar(1)?;
            grammar.LoadDictation(PCWSTR::null(), SPLO_STATIC)?;
            grammar.SetDictationState(SPRS_ACTIVE)?;
            Ok(Self {
                context,
                _grammar: grammar,
                _recogniser: recogniser,
                alternatives,
            })
        }
    }

    fn run(&self, sound: &Sound, tell: &impl Fn(RecognitionProgress)) -> windows::core::Result<()> {
        let mut spoken = false;
        while !sound.is_abandoned() {
            // Running out of time is a way of waking up, not a failure.
            let _ = unsafe { self.context.WaitForNotifyEvent(100) };
            while let Some(event) = self.next_event()? {
                match event.kind {
                    SPEI_END_SR_STREAM => return Ok(()),
                    SPEI_SOUND_START => tell(RecognitionProgress::SoundStart),
                    SPEI_SOUND_END => tell(RecognitionProgress::SoundEnd),
                    SPEI_PHRASE_START => {
                        spoken = true;
                        tell(RecognitionProgress::SpeechStart);
                    }
                    SPEI_FALSE_RECOGNITION => {
                        tell(RecognitionProgress::SpeechEnd);
                        tell(RecognitionProgress::NoMatch);
                    }
                    kind @ (SPEI_HYPOTHESIS | SPEI_RECOGNITION) => {
                        let last = kind == SPEI_RECOGNITION;
                        if last {
                            tell(RecognitionProgress::SpeechEnd);
                        }
                        let words = event.result.map(|result| self.words(&result, last));
                        if let Some(alternatives) = words.filter(|words| !words.is_empty()) {
                            tell(RecognitionProgress::Result { last, alternatives });
                        }
                    }
                    _ => {}
                }
            }
            if !spoken && !sound.is_finished() && sound.heard_seconds() >= PATIENCE_SECONDS {
                spoken = true;
                tell(RecognitionProgress::NoSpeech);
            }
        }
        Ok(())
    }

    fn next_event(&self) -> windows::core::Result<Option<Event>> {
        let (mut event, mut count) = (SPEVENT::default(), 0);
        unsafe { self.context.GetEvents(1, &mut event, &mut count)? };
        if count == 0 {
            return Ok(None);
        }
        // Two fields of 16 bits: which event it is, and what its parameter holds.
        let (kind, holds) = (event._bitfield & 0xffff, event._bitfield >> 16);
        let result = (holds == SPET_LPARAM_IS_OBJECT.0 && event.lParam.0 != 0)
            // The event owns a reference, which this takes over.
            .then(|| unsafe { windows::core::IUnknown::from_raw(event.lParam.0 as *mut _) })
            .and_then(|object| object.cast::<ISpRecoResult>().ok());
        Ok(Some(Event {
            kind: SPEVENTENUM(kind),
            result,
        }))
    }

    /// What the recogniser made of a phrase. Only its final words come with alternatives.
    fn words(&self, result: &ISpRecoResult, last: bool) -> Vec<SpeechAlternative> {
        let mut words: Vec<_> = heard(result).into_iter().collect();
        if last && self.alternatives > 1 {
            let mut others: Vec<Option<ISpPhraseAlt>> = vec![None; self.alternatives.into()];
            let mut count = 0;
            let found =
                unsafe { result.GetAlternates(0, WHOLE_PHRASE, &mut others, &mut count) }.is_ok();
            for other in others.iter().flatten().filter(|_| found) {
                if let Some(other) = heard(other)
                    && words
                        .iter()
                        .all(|known| known.transcript != other.transcript)
                {
                    words.push(other);
                }
            }
            words.truncate(self.alternatives.into());
        }
        words
    }
}

struct Event {
    kind: SPEVENTENUM,
    result: Option<ISpRecoResult>,
}

fn heard(phrase: &ISpPhrase) -> Option<SpeechAlternative> {
    unsafe {
        let mut text = PWSTR::null();
        phrase
            .GetText(WHOLE_PHRASE, WHOLE_PHRASE, true, &mut text, None)
            .ok()?;
        let transcript = owned_wide_string(text);
        let confidence = phrase.GetPhrase().map_or(0.0, |description| {
            let confidence = (*description).Base.Rule.SREngineConfidence;
            CoTaskMemFree(Some(description.cast()));
            confidence
        });
        (!transcript.is_empty() && transcript.len() <= MAX_TRANSCRIPT_BYTES).then(|| {
            SpeechAlternative {
                transcript,
                confidence: (confidence.clamp(0.0, 1.0) * 1000.0) as u16,
            }
        })
    }
}

#[cfg(test)]
mod tests;
