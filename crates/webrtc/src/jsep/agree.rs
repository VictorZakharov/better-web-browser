//! What both sides settle on once there is an answer.

use super::*;
use crate::codecs;

impl Negotiator {
    pub(super) fn local_answer(&mut self, applied: Applied, changes: &mut Changes) {
        self.use_credentials(&applied.description, changes);
        if let Some(transport) = applied.description.transport() {
            self.dtls_client = Some(transport.setup == Some(Setup::Active));
        }
        let final_answer = applied.kind == Kind::Answer;
        let remote = self.pending_remote.clone().expect("checked before");
        self.agree(&applied.description, &remote.description, false, changes);
        if final_answer {
            self.current_local = Some(applied);
            self.current_remote = Some(remote);
            self.pending_local = None;
            self.pending_remote = None;
            self.signaling = Signaling::Stable;
        } else {
            self.pending_local = Some(applied);
            self.signaling = Signaling::HaveLocalProvisional;
        }
    }

    pub(super) fn remote_answer(&mut self, applied: Applied, changes: &mut Changes) {
        if let Some(transport) = applied.description.transport() {
            self.dtls_client = Some(transport.setup == Some(Setup::Passive));
        }
        let final_answer = applied.kind == Kind::Answer;
        let local = self.pending_local.clone().expect("checked before");
        self.agree(&local.description, &applied.description, true, changes);
        if final_answer {
            self.current_local = Some(local);
            self.current_remote = Some(applied);
            self.pending_local = None;
            self.pending_remote = None;
            self.signaling = Signaling::Stable;
        } else {
            self.pending_remote = Some(applied);
            self.signaling = Signaling::HaveRemoteProvisional;
        }
    }

    /// Both descriptions are there. Works out what each section does from now on, and describes
    /// the other side so that the connection can follow it.
    fn agree(
        &mut self,
        ours: &Description,
        theirs: &Description,
        offered: bool,
        changes: &mut Changes,
    ) {
        let controlling = *self.controlling.get_or_insert(offered);
        let client = self.dtls_client.unwrap_or(!offered);
        let mut remote = Description {
            session: 1,
            version: self.version,
            ..Description::default()
        };
        for (own, their) in ours.sections.iter().zip(&theirs.sections) {
            let refused = ours.is_rejected(own) || theirs.is_rejected(their);
            let mut section = Section::new(own.kind.clone(), own.mid.clone());
            section.protocol.clone_from(&own.protocol);
            section.formats.clone_from(&own.formats);
            section.transport = theirs.transport().cloned().unwrap_or_default();
            // The connection takes the opposite of what it reads here.
            section.transport.setup = Some(if client {
                Setup::Passive
            } else {
                Setup::Active
            });
            section.sctp_port = their.sctp_port;
            section.max_message_size = their.max_message_size;
            if refused {
                section.port = 0;
                section.direction = Direction::Inactive;
            } else {
                remote.bundle.push(own.mid.clone());
            }
            if own.kind.is_media() {
                self.agree_on_media(own, their, refused, offered, &mut section);
            }
            remote.sections.push(section);
        }
        if !remote.bundle.is_empty() {
            changes.agreed = Some(Agreement {
                remote,
                controlling,
                credentials: self.credentials.clone(),
            });
        }
    }

    fn agree_on_media(
        &mut self,
        own: &Section,
        their: &Section,
        refused: bool,
        offered: bool,
        section: &mut Section,
    ) {
        let direction = own.direction.intersection(their.direction.reversed());
        // The answer decides on codecs and extensions.
        let (offer, answer) = if offered { (own, their) } else { (their, own) };
        let mut agreed = codecs::common(&answer.codecs, &offer.codecs);
        agreed = codecs::common(&agreed, &codecs::supported(&own.kind));
        let extensions: Vec<_> = answer
            .extensions
            .iter()
            .filter(|(_, uri)| offer.extensions.iter().any(|(_, known)| known == uri))
            .filter(|(_, uri)| {
                codecs::extensions(&own.kind)
                    .iter()
                    .any(|(_, own)| own == uri)
            })
            .cloned()
            .collect();
        let refused = refused || agreed.is_empty();
        if let Some(transceiver) = self.find_mid(&own.mid) {
            if refused {
                transceiver.stopping = true;
            } else {
                transceiver.current = Some(direction);
                transceiver.codecs.clone_from(&agreed);
                transceiver.extensions.clone_from(&extensions);
                transceiver.peer_parameters = their
                    .codecs
                    .iter()
                    .find(|codec| codecs::same_coding(codec, &agreed[0]))
                    .map(|codec| codec.parameters.clone())
                    .unwrap_or_default();
            }
        }
        if agreed.is_empty() {
            section.direction = Direction::Inactive;
            return;
        }
        section.formats = agreed
            .iter()
            .map(|codec| codec.payload.to_string())
            .collect();
        section.codecs = agreed;
        section.extensions = extensions;
        if !refused {
            section.direction = direction.reversed();
        }
    }
}
