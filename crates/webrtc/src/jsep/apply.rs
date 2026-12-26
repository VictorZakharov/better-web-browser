//! Applies descriptions: `setLocalDescription` and `setRemoteDescription`.

use super::*;

impl Negotiator {
    pub(crate) fn apply(&mut self, side: Side, kind: Kind, text: &str) -> Result<Changes> {
        if kind == Kind::Rollback {
            return self.roll_back(side);
        }
        let mut changes = Changes::default();
        // Two offers crossed: the side that yields takes its own back.
        // https://www.w3.org/TR/webrtc/#dom-peerconnection-setremotedescription
        if side == Side::Remote
            && kind == Kind::Offer
            && self.signaling == Signaling::HaveLocalOffer
        {
            self.check(side, kind, text, Signaling::Stable)?;
            changes = self.roll_back(Side::Local)?;
        }
        let description = self.check(side, kind, text, self.signaling)?;
        if self.signaling == Signaling::Stable {
            self.saved = Some(Saved {
                transceivers: self.transceivers.clone(),
                credentials: self.credentials.clone(),
                data: self.data.clone(),
            });
        }
        let applied = Applied {
            kind,
            description,
            text: text.into(),
        };
        match (side, kind) {
            (Side::Local, Kind::Offer) => self.local_offer(applied, &mut changes),
            (Side::Local, _) => self.local_answer(applied, &mut changes),
            (Side::Remote, Kind::Offer) => self.remote_offer(applied),
            (Side::Remote, _) => self.remote_answer(applied, &mut changes),
        }
        self.receive(side, kind, &mut changes);
        if kind == Kind::Answer {
            self.settle();
        }
        Ok(changes)
    }

    /// Everything that can be wrong, before anything changes.
    fn check(
        &self,
        side: Side,
        kind: Kind,
        text: &str,
        signaling: Signaling,
    ) -> Result<Description> {
        use Signaling::{
            HaveLocalOffer, HaveLocalProvisional, HaveRemoteOffer, HaveRemoteProvisional, Stable,
        };
        let allowed = match (side, kind) {
            (Side::Local, Kind::Offer) => matches!(signaling, Stable | HaveLocalOffer),
            (Side::Local, _) => matches!(signaling, HaveRemoteOffer | HaveLocalProvisional),
            (Side::Remote, Kind::Offer) => matches!(signaling, Stable | HaveRemoteOffer),
            (Side::Remote, _) => matches!(signaling, HaveLocalOffer | HaveRemoteProvisional),
        };
        if !allowed {
            return Err(Error::new(
                ErrorKind::InvalidState,
                format!(
                    "a {} {} is not possible in the state {}",
                    if side == Side::Local {
                        "local"
                    } else {
                        "remote"
                    },
                    kind.name(),
                    signaling.name()
                ),
            ));
        }
        let description =
            Description::parse(text).map_err(|reason| Error::new(ErrorKind::Sdp, reason))?;
        let invalid = |reason: &str| Err(Error::new(ErrorKind::InvalidAccess, reason));
        let offer = match (side, kind) {
            (_, Kind::Offer) => None,
            (Side::Local, _) => self.pending_remote.as_ref(),
            (Side::Remote, _) => self.pending_local.as_ref(),
        };
        if let Some(offer) = offer {
            let same = |ours: &Section, theirs: &Section| {
                ours.mid == theirs.mid && ours.kind == theirs.kind
            };
            let offered = &offer.description.sections;
            if offered.len() != description.sections.len()
                || !offered
                    .iter()
                    .zip(&description.sections)
                    .all(|(ours, theirs)| same(ours, theirs))
            {
                return invalid("the answer's sections differ from the offer's");
            }
            let either = description
                .sections
                .iter()
                .any(|section| section.transport.setup == Some(Setup::Either));
            if kind == Kind::Answer && either {
                return invalid("an answer has to settle a=setup");
            }
        }
        let connected = description
            .sections
            .iter()
            .filter(|section| !description.is_rejected(section))
            .collect::<Vec<_>>();
        if connected.iter().any(|section| {
            section.transport.ice_user.is_empty() || section.transport.ice_password.is_empty()
        }) {
            return invalid("a section has no a=ice-ufrag or a=ice-pwd");
        }
        if connected
            .iter()
            .any(|section| section.transport.fingerprint.is_empty())
        {
            return invalid("a section has no a=fingerprint");
        }
        if kind != Kind::Offer && connected.len() > 1 {
            // Breeze offers to bundle everything and refuses what an offer leaves outside.
            let separate = connected
                .iter()
                .any(|section| !description.bundle.contains(&section.mid));
            if separate {
                return invalid("the answer does not bundle every section");
            }
        }
        if side == Side::Local {
            self.check_own(kind, &description, &connected)?;
        }
        Ok(description)
    }

    /// Pages do edit descriptions before setting them, and browsers let them. What identifies
    /// this connection has to stay.
    fn check_own(
        &self,
        kind: Kind,
        description: &Description,
        connected: &[&Section],
    ) -> Result<()> {
        let invalid = |reason: &str| {
            Err(Error::new(
                ErrorKind::InvalidModification,
                reason.to_owned(),
            ))
        };
        let own = |section: &&Section| {
            let user = &section.transport.ice_user;
            section.transport.fingerprint == self.fingerprint
                && (*user == self.credentials.0
                    || self
                        .next_credentials
                        .as_ref()
                        .is_some_and(|next| *user == next.0))
        };
        if !connected.iter().all(own) {
            return invalid("the description is not from this connection");
        }
        if kind == Kind::Offer {
            let known = |section: &Section| {
                description.is_rejected(section)
                    || section.kind == sdp::Kind::Application
                    || self.proposed.iter().any(|(mid, _)| *mid == section.mid)
                    || self
                        .transceivers
                        .iter()
                        .any(|transceiver| transceiver.mid.as_ref() == Some(&section.mid))
            };
            if !description.sections.iter().all(known) {
                return invalid("the offer has a section that createOffer did not write");
            }
        }
        Ok(())
    }

    pub(super) fn use_credentials(&mut self, description: &Description, changes: &mut Changes) {
        let used = description
            .transport()
            .map(|transport| transport.ice_user.clone());
        let next = self
            .next_credentials
            .take_if(|next| Some(&next.0) == used.as_ref());
        let restarted = next.is_some();
        if let Some(next) = next {
            self.credentials = next;
        }
        if used.is_some() && (restarted || self.local().is_none()) {
            self.candidates.clear();
            self.candidates_complete = false;
            changes.gather = true;
        }
    }

    fn local_offer(&mut self, applied: Applied, changes: &mut Changes) {
        self.use_credentials(&applied.description, changes);
        let proposed = std::mem::take(&mut self.proposed);
        for section in &applied.description.sections {
            if section.kind == sdp::Kind::Application {
                self.data = Some(section.mid.clone());
            } else if let Some((mid, id)) = proposed.iter().find(|(mid, _)| *mid == section.mid)
                && let Ok(transceiver) = self.transceiver(*id)
            {
                transceiver.mid = Some(mid.clone());
            }
        }
        self.pending_local = Some(applied);
        self.signaling = Signaling::HaveLocalOffer;
    }

    fn remote_offer(&mut self, applied: Applied) {
        // A repeated offer replaces the first one, and what that brought.
        if let Some(saved) = self.saved.clone()
            && self.signaling == Signaling::HaveRemoteOffer
        {
            self.restore(&saved);
        }
        for section in &applied.description.sections {
            if applied.description.is_rejected(section) {
                continue;
            }
            if section.kind == sdp::Kind::Application {
                self.data = Some(section.mid.clone());
            }
            if !section.kind.is_media() || self.find_mid(&section.mid).is_some() {
                continue;
            }
            let free = section.direction.sends().then(|| {
                self.transceivers.iter_mut().find(|transceiver| {
                    transceiver.by_add_track
                        && transceiver.mid.is_none()
                        && transceiver.kind == section.kind
                        && !transceiver.stopping
                        && !transceiver.stopped
                })
            });
            // A section that only receives can use what `addTrack` prepared as well.
            let free = match free {
                Some(found) => found,
                None => self.transceivers.iter_mut().find(|transceiver| {
                    transceiver.by_add_track
                        && transceiver.mid.is_none()
                        && transceiver.kind == section.kind
                        && section.direction.receives()
                        && !transceiver.stopping
                        && !transceiver.stopped
                }),
            };
            if let Some(transceiver) = free {
                transceiver.mid = Some(section.mid.clone());
                continue;
            }
            let id = self.add_transceiver(TransceiverOptions {
                kind: section.kind.clone(),
                direction: Direction::RecvOnly,
                track: String::new(),
                streams: Vec::new(),
                by_add_track: false,
            });
            let transceiver = self.transceivers.last_mut().expect("just added");
            debug_assert_eq!(transceiver.id, id);
            transceiver.mid = Some(section.mid.clone());
            transceiver.by_remote = true;
        }
        self.pending_remote = Some(applied);
        self.signaling = Signaling::HaveRemoteOffer;
    }

    /// Starts and ends incoming tracks as the remote side's directions say.
    /// https://www.w3.org/TR/webrtc/#process-remote-tracks
    fn receive(&mut self, side: Side, kind: Kind, changes: &mut Changes) {
        // A remote offer announces its tracks at once; everything else waits for an answer.
        let remote = match (side, kind) {
            (Side::Remote, _) => self.remote().map(|applied| applied.description.clone()),
            (Side::Local, Kind::Answer | Kind::ProvisionalAnswer) => {
                self.remote().map(|applied| applied.description.clone())
            }
            (Side::Local, _) => None,
        };
        let Some(remote) = remote else { return };
        for transceiver in &mut self.transceivers {
            let Some(section) = transceiver
                .mid
                .as_deref()
                .and_then(|mid| remote.section(mid))
            else {
                continue;
            };
            let offered = side == Side::Remote && kind == Kind::Offer;
            let wanted = offered || transceiver.current.is_some_and(Direction::receives);
            let receiving = !remote.is_rejected(section)
                && section.direction.sends()
                && !transceiver.stopping
                && (transceiver.remote.receiving || side == Side::Remote)
                && wanted;
            let mut streams: Vec<String> = section
                .streams
                .iter()
                .map(|(stream, _)| stream.clone())
                .filter(|stream| stream != "-" && !stream.is_empty())
                .collect();
            streams.dedup();
            let track = section
                .streams
                .first()
                .map(|(_, track)| track.clone())
                .unwrap_or_default();
            let next = if receiving {
                Remote {
                    receiving,
                    track,
                    streams,
                }
            } else {
                Remote {
                    receiving: false,
                    track: transceiver.remote.track.clone(),
                    streams: Vec::new(),
                }
            };
            if next == transceiver.remote {
                continue;
            }
            match (transceiver.remote.receiving, receiving) {
                (_, true) => changes.added.push(transceiver.id),
                (true, false) => changes.removed.push(transceiver.id),
                (false, false) => {}
            }
            transceiver.remote = next;
        }
    }

    /// A final answer makes stopping permanent and ends the chance to roll back.
    fn settle(&mut self) {
        self.saved = None;
        for transceiver in &mut self.transceivers {
            transceiver.by_remote = false;
            if transceiver.stopping && transceiver.mid.is_some() {
                transceiver.stopped = true;
                transceiver.direction = Direction::Inactive;
                transceiver.current = None;
            }
        }
        self.transceivers.retain(|transceiver| !transceiver.stopped);
        if let (Some(mid), Some(current)) = (&self.data, &self.current_local) {
            let refused = current
                .description
                .section(mid)
                .is_none_or(|section| current.description.is_rejected(section));
            if refused {
                self.data = None;
            }
        }
    }

    fn roll_back(&mut self, side: Side) -> Result<Changes> {
        let allowed = match side {
            Side::Local => self.signaling == Signaling::HaveLocalOffer,
            Side::Remote => self.signaling == Signaling::HaveRemoteOffer,
        };
        // Either side may take back the offer that is open, whoever made it.
        let open = matches!(
            self.signaling,
            Signaling::HaveLocalOffer | Signaling::HaveRemoteOffer
        );
        if !allowed && !open {
            return Err(Error::new(
                ErrorKind::InvalidState,
                format!(
                    "nothing to roll back in the state {}",
                    self.signaling.name()
                ),
            ));
        }
        let mut changes = Changes::default();
        if let Some(saved) = self.saved.take() {
            let receiving: Vec<_> = self
                .transceivers
                .iter()
                .filter(|transceiver| transceiver.remote.receiving)
                .map(|transceiver| transceiver.id)
                .collect();
            self.restore(&saved);
            changes.removed = receiving
                .into_iter()
                .filter(|id| {
                    !self
                        .transceivers
                        .iter()
                        .any(|transceiver| transceiver.id == *id && transceiver.remote.receiving)
                })
                .collect();
            if self.credentials != saved.credentials {
                // The restart was not taken back, only its offer.
                self.next_credentials = Some(new_credentials());
                self.credentials = saved.credentials;
            }
            self.data = saved.data;
        }
        self.pending_local = None;
        self.pending_remote = None;
        self.signaling = Signaling::Stable;
        Ok(changes)
    }

    fn restore(&mut self, saved: &Saved) {
        self.transceivers
            .retain(|transceiver| !transceiver.by_remote || transceiver.used_or(saved));
        for transceiver in &mut self.transceivers {
            let before = saved
                .transceivers
                .iter()
                .find(|before| before.id == transceiver.id);
            transceiver.mid = before.and_then(|before| before.mid.clone());
            transceiver.current = before.and_then(|before| before.current);
            transceiver.codecs = before
                .map(|before| before.codecs.clone())
                .unwrap_or_default();
            transceiver.remote = before
                .map(|before| before.remote.clone())
                .unwrap_or_default();
            transceiver.by_remote &= before.is_some();
        }
    }
}

impl Transceiver {
    /// Whether the page began to send on a transceiver that the remote offer brought, or it was
    /// there before.
    fn used_or(&self, saved: &Saved) -> bool {
        self.by_add_track || saved.transceivers.iter().any(|before| before.id == self.id)
    }
}
