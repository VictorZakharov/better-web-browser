//! Writes offers and answers.

use super::*;
use crate::codecs;

const MEDIA_PROTOCOL: &str = "UDP/TLS/RTP/SAVPF";
const DATA_PROTOCOL: &str = "UDP/DTLS/SCTP";
const DATA_FORMAT: &str = "webrtc-datachannel";

impl Negotiator {
    /// https://www.rfc-editor.org/rfc/rfc8829#section-5.2
    pub(crate) fn create_offer(&mut self, restart: bool) -> Result<String> {
        if !matches!(
            self.signaling,
            Signaling::Stable | Signaling::HaveLocalOffer
        ) {
            return Err(Error::new(
                ErrorKind::InvalidState,
                "the remote offer has to be answered first",
            ));
        }
        if restart {
            self.restart_ice();
        }
        self.proposed.clear();
        let mut waiting: Vec<u32> = self
            .transceivers
            .iter()
            .filter(|transceiver| {
                transceiver.mid.is_none() && !transceiver.stopping && !transceiver.stopped
            })
            .map(|transceiver| transceiver.id)
            .collect();
        waiting.reverse();
        let mut sections = Vec::new();
        for old in self.previous_sections() {
            sections.push(self.offered_again(&old, &mut waiting));
        }
        while let Some(id) = waiting.pop() {
            sections.push(self.offered_new(id));
        }
        let has_data = sections
            .iter()
            .any(|section: &Section| section.kind == sdp::Kind::Application);
        if self.wants_data && !has_data {
            let mid = self.data.clone().unwrap_or_else(|| self.new_mid());
            sections.push(self.data_section(mid, Setup::Either));
        }
        Ok(self.describe(sections).to_string())
    }

    /// The sections of the last descriptions keep their places for ever.
    fn previous_sections(&self) -> Vec<Section> {
        self.local()
            .into_iter()
            .chain(self.remote())
            .map(|applied| &applied.description.sections)
            .max_by_key(|sections| sections.len())
            .cloned()
            .unwrap_or_default()
    }

    fn offered_again(&mut self, old: &Section, waiting: &mut Vec<u32>) -> Section {
        if old.kind == sdp::Kind::Application {
            return self.data_section(old.mid.clone(), Setup::Either);
        }
        let used = self
            .find_mid(&old.mid)
            .filter(|transceiver| !transceiver.stopped)
            .map(|transceiver| (transceiver.id, transceiver.stopping));
        match used {
            Some((id, false)) => self.media_section(id, old.mid.clone(), Setup::Either),
            Some((_, true)) => refused(old),
            // A refused place is free for something new.
            None => match waiting.pop() {
                Some(id) => self.offered_new(id),
                None => refused(old),
            },
        }
    }

    fn offered_new(&mut self, id: u32) -> Section {
        let mid = self.new_mid();
        self.proposed.push((mid.clone(), id));
        self.media_section(id, mid, Setup::Either)
    }

    fn new_mid(&mut self) -> String {
        loop {
            let mid = self.next_mid.to_string();
            self.next_mid += 1;
            let used = self
                .local()
                .into_iter()
                .chain(self.remote())
                .any(|applied| applied.description.section(&mid).is_some());
            if !used {
                return mid;
            }
        }
    }

    fn media_section(&self, id: u32, mid: String, setup: Setup) -> Section {
        let transceiver = self
            .transceivers
            .iter()
            .find(|transceiver| transceiver.id == id)
            .expect("the caller took the number from this list");
        let mut section = Section::new(transceiver.kind.clone(), mid);
        section.protocol = MEDIA_PROTOCOL.into();
        section.direction = transceiver.direction;
        section.transport = self.transport(setup);
        section.extensions = if transceiver.extensions.is_empty() {
            self.agreed_extensions(&transceiver.kind)
        } else {
            transceiver.extensions.clone()
        };
        section.streams = transceiver.announced();
        section.codecs = codecs::offered(
            &transceiver.kind,
            transceiver.preferences.as_deref(),
            &self.known_codecs(),
        );
        section.formats = section
            .codecs
            .iter()
            .map(|codec| codec.payload.to_string())
            .collect();
        section
    }

    /// An extension keeps its number in every section of a bundle.
    fn agreed_extensions(&self, kind: &sdp::Kind) -> Vec<(u8, String)> {
        let agreed: Vec<_> = self
            .transceivers
            .iter()
            .flat_map(|transceiver| &transceiver.extensions)
            .collect();
        let mut result: Vec<(u8, String)> = Vec::new();
        for (id, uri) in codecs::extensions(kind) {
            let taken = |id: u8, result: &[(u8, String)]| {
                agreed.iter().any(|(used, _)| *used == id)
                    || result.iter().any(|(used, _)| *used == id)
            };
            let id = match agreed.iter().find(|(_, known)| *known == uri) {
                Some((known, _)) => *known,
                None if !taken(id, &result) => id,
                None => match (5..15).find(|id| !taken(*id, &result)) {
                    Some(free) => free,
                    None => continue,
                },
            };
            result.push((id, uri));
        }
        result
    }

    fn data_section(&self, mid: String, setup: Setup) -> Section {
        let mut section = Section::new(sdp::Kind::Application, mid);
        section.protocol = DATA_PROTOCOL.into();
        section.formats = vec![DATA_FORMAT.into()];
        section.transport = self.transport(setup);
        section.sctp_port = Some(5000);
        section.max_message_size = Some(MAX_MESSAGE_SIZE);
        section
    }

    fn describe(&mut self, sections: Vec<Section>) -> Description {
        self.version += 1;
        Description {
            session: self.session,
            version: self.version,
            bundle: sections
                .iter()
                .filter(|section| section.port != 0)
                .map(|section| section.mid.clone())
                .collect(),
            sections,
        }
    }

    /// https://www.rfc-editor.org/rfc/rfc8829#section-5.3
    pub(crate) fn create_answer(&mut self) -> Result<String> {
        if !matches!(
            self.signaling,
            Signaling::HaveRemoteOffer | Signaling::HaveLocalProvisional
        ) {
            return Err(Error::new(
                ErrorKind::InvalidState,
                "there is no remote offer to answer",
            ));
        }
        let offer = self
            .pending_remote
            .as_ref()
            .expect("the signaling state says so")
            .description
            .clone();
        let restarted = self.current_remote.as_ref().is_some_and(|current| {
            let user = |description: &Description| {
                description
                    .transport()
                    .map(|transport| transport.ice_user.clone())
            };
            user(&current.description).is_some() && user(&current.description) != user(&offer)
        });
        if restarted && self.next_credentials.is_none() {
            self.restart_ice();
        }
        // The established role stays; otherwise the answerer starts, which saves a round trip.
        let offered = offer.transport().and_then(|transport| transport.setup);
        let setup = match (offered, self.dtls_client) {
            (Some(Setup::Active), _) | (_, Some(false)) => Setup::Passive,
            _ => Setup::Active,
        };
        let shared = bundled(&offer);
        let sections = offer
            .sections
            .iter()
            .enumerate()
            .map(|(index, offered)| {
                let connected = !offer.is_rejected(offered)
                    && (Some(index) == shared || offer.bundle.contains(&offered.mid));
                if connected {
                    self.answered(offered, setup)
                } else {
                    refused(offered)
                }
            })
            .collect();
        Ok(self.describe(sections).to_string())
    }

    fn answered(&mut self, offered: &Section, setup: Setup) -> Section {
        match offered.kind {
            sdp::Kind::Application if offered.protocol.contains("SCTP") => {
                let mut section = self.data_section(offered.mid.clone(), setup);
                section.protocol.clone_from(&offered.protocol);
                section
            }
            sdp::Kind::Audio | sdp::Kind::Video => {
                let transport = self.transport(setup);
                let Some(transceiver) = self.find_mid(&offered.mid) else {
                    return refused(offered);
                };
                let ours =
                    codecs::offered(&transceiver.kind, transceiver.preferences.as_deref(), &[]);
                let mut agreed = codecs::common(&offered.codecs, &ours);
                if transceiver.preferences.is_some() {
                    let rank =
                        |codec: &Codec| ours.iter().position(|own| codecs::same_coding(own, codec));
                    let (mut main, resent): (Vec<_>, Vec<_>) =
                        agreed.into_iter().partition(|codec| !codec.is("rtx"));
                    main.sort_by_key(rank);
                    main.extend(resent);
                    agreed = main;
                }
                if transceiver.stopping || transceiver.stopped || agreed.is_empty() {
                    return refused(offered);
                }
                let known = codecs::extensions(&transceiver.kind);
                let mut section = Section::new(offered.kind.clone(), offered.mid.clone());
                section.protocol.clone_from(&offered.protocol);
                section.transport = transport;
                section.direction = transceiver
                    .direction
                    .intersection(offered.direction.reversed());
                section.streams = transceiver.announced();
                section.formats = agreed
                    .iter()
                    .map(|codec| codec.payload.to_string())
                    .collect();
                section.codecs = agreed;
                section.extensions = offered
                    .extensions
                    .iter()
                    .filter(|(_, uri)| known.iter().any(|(_, own)| own == uri))
                    .cloned()
                    .collect();
                section
            }
            _ => refused(offered),
        }
    }
}

impl Transceiver {
    /// The wish counts, not what was agreed: a refused sender is announced and tries again only
    /// when the page changes something.
    fn announced(&self) -> Vec<(String, String)> {
        if !self.direction.sends() {
            return Vec::new();
        }
        if self.streams.is_empty() {
            return vec![("-".into(), self.track.clone())];
        }
        self.streams
            .iter()
            .map(|stream| (stream.clone(), self.track.clone()))
            .collect()
    }
}

/// Port zero says no, and the rest of the line has to stay.
fn refused(offered: &Section) -> Section {
    let mut section = Section::new(offered.kind.clone(), offered.mid.clone());
    section.port = 0;
    section.protocol.clone_from(&offered.protocol);
    section.formats.clone_from(&offered.formats);
    section.direction = Direction::Inactive;
    section
}
