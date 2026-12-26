//! Session descriptions, as far as WebRTC uses them. Parsing keeps what negotiation needs and
//! ignores the rest; writing produces the sections JSEP prescribes.
//!
//! https://www.rfc-editor.org/rfc/rfc8829#section-5
//! https://www.rfc-editor.org/rfc/rfc8866

mod parse;
#[cfg(test)]
mod tests;
mod write;

#[cfg(test)]
pub(crate) use self::tests::CHROME_OFFER;
use std::fmt;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Description {
    pub session: u64,
    pub version: u64,
    /// The sections that share one transport. Breeze only connects such sections.
    pub bundle: Vec<String>,
    pub sections: Vec<Section>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub kind: Kind,
    pub port: u16,
    pub protocol: String,
    /// The payload types, or the names of other formats, in the order of preference.
    pub formats: Vec<String>,
    pub mid: String,
    pub direction: Direction,
    pub transport: Transport,
    pub codecs: Vec<Codec>,
    pub extensions: Vec<(u8, String)>,
    /// Stream and track identifiers of what the section's author sends.
    pub streams: Vec<(String, String)>,
    pub candidates: Vec<String>,
    pub candidates_complete: bool,
    pub sctp_port: Option<u16>,
    pub max_message_size: Option<u64>,
    pub bundle_only: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Transport {
    pub ice_user: String,
    pub ice_password: String,
    pub fingerprint: String,
    pub setup: Option<Setup>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Audio,
    Video,
    Application,
    Other(String),
}

impl Kind {
    pub fn parse(name: &str) -> Self {
        match name {
            "audio" => Self::Audio,
            "video" => Self::Video,
            "application" => Self::Application,
            other => Self::Other(other.into()),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Audio => "audio",
            Self::Video => "video",
            Self::Application => "application",
            Self::Other(name) => name,
        }
    }

    pub fn is_media(&self) -> bool {
        matches!(self, Self::Audio | Self::Video)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setup {
    Either,
    Active,
    Passive,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Codec {
    pub payload: u8,
    /// Name, clock rate and channels, such as `opus/48000/2`.
    pub name: String,
    pub parameters: String,
    pub feedback: Vec<String>,
}

impl Codec {
    pub fn is(&self, name: &str) -> bool {
        self.name
            .split('/')
            .next()
            .is_some_and(|own| own.eq_ignore_ascii_case(name))
    }

    pub fn parameter(&self, name: &str) -> Option<&str> {
        self.parameters
            .split(';')
            .filter_map(|pair| pair.trim().split_once('='))
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    }
}

/// Who sends in a section, from its author's point of view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    #[default]
    SendRecv,
    SendOnly,
    RecvOnly,
    Inactive,
}

impl Direction {
    pub fn new(send: bool, receive: bool) -> Self {
        match (send, receive) {
            (true, true) => Self::SendRecv,
            (true, false) => Self::SendOnly,
            (false, true) => Self::RecvOnly,
            (false, false) => Self::Inactive,
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "sendrecv" => Self::SendRecv,
            "sendonly" => Self::SendOnly,
            "recvonly" => Self::RecvOnly,
            "inactive" => Self::Inactive,
            _ => return None,
        })
    }

    pub fn sends(self) -> bool {
        matches!(self, Self::SendRecv | Self::SendOnly)
    }

    pub fn receives(self) -> bool {
        matches!(self, Self::SendRecv | Self::RecvOnly)
    }

    /// The same section from the other side.
    pub fn reversed(self) -> Self {
        Self::new(self.receives(), self.sends())
    }

    pub fn intersection(self, other: Self) -> Self {
        Self::new(
            self.sends() && other.sends(),
            self.receives() && other.receives(),
        )
    }
}

impl fmt::Display for Direction {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::SendRecv => "sendrecv",
            Self::SendOnly => "sendonly",
            Self::RecvOnly => "recvonly",
            Self::Inactive => "inactive",
        })
    }
}

impl Section {
    pub fn new(kind: Kind, mid: String) -> Self {
        Self {
            kind,
            port: 9,
            protocol: String::new(),
            formats: Vec::new(),
            mid,
            direction: Direction::default(),
            transport: Transport::default(),
            codecs: Vec::new(),
            extensions: Vec::new(),
            streams: Vec::new(),
            candidates: Vec::new(),
            candidates_complete: false,
            sctp_port: None,
            max_message_size: None,
            bundle_only: false,
        }
    }
}

impl Description {
    pub fn parse(text: &str) -> Result<Self, String> {
        parse::description(text)
    }

    /// A section without a port is refused, unless it uses the bundle's transport.
    pub fn is_rejected(&self, section: &Section) -> bool {
        section.port == 0 && !section.bundle_only && !self.bundle.contains(&section.mid)
    }

    pub fn section(&self, mid: &str) -> Option<&Section> {
        self.sections.iter().find(|section| section.mid == mid)
    }

    /// The transport that everything runs over.
    pub fn transport(&self) -> Option<&Transport> {
        self.sections
            .iter()
            .find(|section| !self.is_rejected(section))
            .map(|section| &section.transport)
    }
}
