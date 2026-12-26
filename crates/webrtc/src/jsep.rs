//! The JavaScript Session Establishment Protocol: what each side sends and receives, and the
//! offers and answers that agree on it.
//!
//! https://www.rfc-editor.org/rfc/rfc8829
//! https://www.w3.org/TR/webrtc/#set-description

mod agree;
mod apply;
mod checks;
mod create;
mod needed;
#[cfg(test)]
mod tests;
mod transceiver;

pub use self::transceiver::TransceiverOptions;
pub(crate) use self::transceiver::{Remote, Transceiver};
use crate::error::{Error, ErrorKind, Result};
use crate::random_bytes;
use crate::random_text;
use crate::sdp::{self, Codec, Description, Direction, Section, Setup, Transport};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Offer,
    ProvisionalAnswer,
    Answer,
    Rollback,
}

impl Kind {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "offer" => Self::Offer,
            "pranswer" => Self::ProvisionalAnswer,
            "answer" => Self::Answer,
            "rollback" => Self::Rollback,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Offer => "offer",
            Self::ProvisionalAnswer => "pranswer",
            Self::Answer => "answer",
            Self::Rollback => "rollback",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Signaling {
    #[default]
    Stable,
    HaveLocalOffer,
    HaveRemoteOffer,
    HaveLocalProvisional,
    HaveRemoteProvisional,
}

impl Signaling {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::HaveLocalOffer => "have-local-offer",
            Self::HaveRemoteOffer => "have-remote-offer",
            Self::HaveLocalProvisional => "have-local-pranswer",
            Self::HaveRemoteProvisional => "have-remote-pranswer",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Applied {
    pub kind: Kind,
    pub description: Description,
    /// The text the page passed, which it reads back unchanged for the remote side.
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Local,
    Remote,
}

/// What the page has to be told after a description was applied.
#[derive(Debug, Default)]
pub(crate) struct Changes {
    /// Transceivers whose incoming track starts, and streams it joins.
    pub added: Vec<u32>,
    pub removed: Vec<u32>,
    /// Both sides agreed. The connection follows this description of the other side.
    pub agreed: Option<Agreement>,
    /// The local side has new credentials, so candidates are gathered (again).
    pub gather: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Agreement {
    pub remote: Description,
    pub controlling: bool,
    pub credentials: (String, String),
}

/// What a rollback returns to.
#[derive(Clone, Debug)]
struct Saved {
    transceivers: Vec<Transceiver>,
    credentials: (String, String),
    data: Option<String>,
}

#[derive(Debug)]
pub(crate) struct Negotiator {
    pub signaling: Signaling,
    pub transceivers: Vec<Transceiver>,
    pub current_local: Option<Applied>,
    pub pending_local: Option<Applied>,
    pub current_remote: Option<Applied>,
    pub pending_remote: Option<Applied>,
    /// The section that carries data channels.
    pub data: Option<String>,
    pub wants_data: bool,
    pub candidates: Vec<String>,
    pub candidates_complete: bool,
    pub fingerprint: String,
    credentials: (String, String),
    next_credentials: Option<(String, String)>,
    /// Whether Breeze is the DTLS client, once that is settled.
    dtls_client: Option<bool>,
    pub controlling: Option<bool>,
    session: u64,
    version: u64,
    next_transceiver: u32,
    next_mid: u32,
    /// The mids that the last offer gave to transceivers without one.
    proposed: Vec<(String, u32)>,
    saved: Option<Saved>,
}

pub(crate) const MAX_MESSAGE_SIZE: u64 = 256 * 1024;

impl Negotiator {
    pub(crate) fn new(fingerprint: String) -> Self {
        let session = random_bytes(8)
            .into_iter()
            .fold(0_u64, |number, byte| number << 8 | u64::from(byte));
        Self {
            signaling: Signaling::Stable,
            transceivers: Vec::new(),
            current_local: None,
            pending_local: None,
            current_remote: None,
            pending_remote: None,
            data: None,
            wants_data: false,
            candidates: Vec::new(),
            candidates_complete: false,
            fingerprint,
            credentials: new_credentials(),
            next_credentials: None,
            dtls_client: None,
            controlling: None,
            // https://www.rfc-editor.org/rfc/rfc8829#section-5.2.1 keeps the top bit clear.
            session: session >> 1,
            version: 1,
            next_transceiver: 1,
            next_mid: 0,
            proposed: Vec::new(),
            saved: None,
        }
    }

    pub(crate) fn credentials(&self) -> &(String, String) {
        &self.credentials
    }

    pub(crate) fn restart_ice(&mut self) {
        self.next_credentials = Some(new_credentials());
    }

    pub(crate) fn local(&self) -> Option<&Applied> {
        self.pending_local.as_ref().or(self.current_local.as_ref())
    }

    pub(crate) fn remote(&self) -> Option<&Applied> {
        self.pending_remote
            .as_ref()
            .or(self.current_remote.as_ref())
    }

    /// The text of a local description, with the candidates found so far.
    pub(crate) fn local_text(&self, applied: &Applied) -> String {
        let mut description = applied.description.clone();
        if let Some(index) = bundled(&description) {
            let section = &mut description.sections[index];
            // Candidates of an earlier generation do not belong to these credentials.
            if section.transport.ice_user == self.credentials.0 {
                section.candidates.clone_from(&self.candidates);
                section.candidates_complete = self.candidates_complete;
            }
        }
        description.to_string()
    }

    /// The section that candidates belong to: everything else shares its transport.
    pub(crate) fn candidate_section(&self) -> Option<(String, usize)> {
        let description = &self.local()?.description;
        let index = bundled(description)?;
        Some((description.sections[index].mid.clone(), index))
    }

    pub(crate) fn transceiver(&mut self, id: u32) -> Result<&mut Transceiver> {
        self.transceivers
            .iter_mut()
            .find(|transceiver| transceiver.id == id)
            .ok_or_else(|| Error::new(ErrorKind::InvalidAccess, "unknown transceiver"))
    }

    /// Every numbered codec that either side has used, so that numbers keep their meaning.
    fn known_codecs(&self) -> Vec<Codec> {
        let mut known: Vec<Codec> = Vec::new();
        for transceiver in &self.transceivers {
            for codec in &transceiver.codecs {
                if !known.iter().any(|known| known.payload == codec.payload) {
                    known.push(codec.clone());
                }
            }
        }
        known
    }

    fn transport(&self, setup: Setup) -> Transport {
        let credentials = self.next_credentials.as_ref().unwrap_or(&self.credentials);
        Transport {
            ice_user: credentials.0.clone(),
            ice_password: credentials.1.clone(),
            fingerprint: self.fingerprint.clone(),
            setup: Some(setup),
        }
    }

    fn find_mid(&mut self, mid: &str) -> Option<&mut Transceiver> {
        self.transceivers
            .iter_mut()
            .find(|transceiver| transceiver.mid.as_deref() == Some(mid))
    }
}

/// The first section that is not refused. Its transport carries the bundle.
fn bundled(description: &Description) -> Option<usize> {
    description
        .sections
        .iter()
        .position(|section| !description.is_rejected(section))
}

fn new_credentials() -> (String, String) {
    (random_text(8), random_text(24))
}
