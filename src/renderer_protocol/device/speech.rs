//! Speech recognition. The page's realm sends the sound of a track, and the recogniser of Windows
//! turns it into words in the browser process; no sound leaves the computer.
//! https://webaudio.github.io/web-speech-api/#speechreco-section

use super::Base64Bytes;
use serde::{Deserialize, Serialize};

/// The most sound that one message carries: a second of 48 kHz.
const MAX_AUDIO_BYTES: usize = 2 * 48_000;
const MAX_LANGUAGE_BYTES: usize = 64;
pub const MAX_SPEECH_ALTERNATIVES: u8 = 20;

/// The page numbers its own sessions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum RecognitionAction {
    /// The languages that this computer understands.
    Languages,
    Start {
        session: u64,
        /// A BCP 47 tag.
        language: String,
        alternatives: u8,
    },
    /// Mono samples of 16 bits, little-endian.
    Audio {
        session: u64,
        rate: u32,
        samples: Base64Bytes,
    },
    /// No more sound comes; what has been said is still recognised.
    Finish { session: u64 },
    /// Nothing more is wanted.
    Abort { session: u64 },
}

impl RecognitionAction {
    pub(super) fn is_bounded(&self) -> bool {
        match self {
            Self::Languages => true,
            Self::Start {
                session,
                language,
                alternatives,
            } => {
                *session != 0
                    && language.len() <= MAX_LANGUAGE_BYTES
                    && (1..=MAX_SPEECH_ALTERNATIVES).contains(alternatives)
            }
            Self::Audio {
                session,
                rate,
                samples,
            } => {
                *session != 0
                    && (8_000..=48_000).contains(rate)
                    && samples.0.len() <= MAX_AUDIO_BYTES
                    && samples.0.len().is_multiple_of(2)
            }
            Self::Finish { session } | Self::Abort { session } => *session != 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum RecognitionProgress {
    SoundStart,
    SpeechStart,
    SpeechEnd,
    SoundEnd,
    /// Words, the likeliest first. The final ones of a phrase follow any number of guesses.
    Result {
        last: bool,
        alternatives: Vec<SpeechAlternative>,
    },
    /// Something was said that the recogniser made no words of.
    NoMatch,
    /// Nobody has spoken for as long as a page may listen in vain.
    NoSpeech,
    Ended,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechAlternative {
    pub transcript: String,
    /// From 0 to 1000.
    pub confidence: u16,
}
