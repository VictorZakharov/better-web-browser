//! Whether the page has to negotiate, because the last agreement no longer says what it wants.
//!
//! https://www.w3.org/TR/webrtc/#dfn-check-if-negotiation-is-needed

use super::*;

impl Negotiator {
    pub(crate) fn needs_negotiation(&self) -> bool {
        if self.next_credentials.is_some() {
            return true;
        }
        let Some(local) = &self.current_local else {
            return self.wants_data
                || self
                    .transceivers
                    .iter()
                    .any(|transceiver| !transceiver.stopping && !transceiver.stopped);
        };
        if self.wants_data && self.data.is_none() {
            return true;
        }
        self.transceivers
            .iter()
            .any(|transceiver| self.is_outdated(transceiver, local))
    }

    fn is_outdated(&self, transceiver: &Transceiver, local: &Applied) -> bool {
        if transceiver.stopped {
            return false;
        }
        if transceiver.stopping {
            // One that was never offered simply goes.
            return transceiver.mid.is_some();
        }
        let sections = transceiver.mid.as_deref().and_then(|mid| {
            let remote = self.current_remote.as_ref()?;
            Some((
                local.description.section(mid)?,
                remote.description.section(mid)?,
            ))
        });
        let Some((ours, theirs)) = sections else {
            return true;
        };
        if transceiver.direction.sends() {
            let announced = |section: &Section| {
                let mut streams: Vec<_> = section
                    .streams
                    .iter()
                    .map(|(stream, _)| stream.clone())
                    .filter(|stream| stream != "-")
                    .collect();
                streams.sort();
                streams
            };
            let mut wanted = transceiver.streams.clone();
            wanted.sort();
            if ours.streams.is_empty() || announced(ours) != wanted {
                return true;
            }
        }
        match local.kind {
            Kind::Offer => {
                transceiver.direction != ours.direction
                    && transceiver.direction != theirs.direction.reversed()
            }
            _ => {
                ours.direction
                    != transceiver
                        .direction
                        .intersection(theirs.direction.reversed())
            }
        }
    }
}
