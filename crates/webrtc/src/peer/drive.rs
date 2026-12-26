//! Moves datagrams and time through the connection, and collects what comes out.

use super::*;
use crate::gather::Found;
use str0m::bwe::BweKind;
use str0m::{Event as Inner, IceConnectionState, Input, Output as Step};

impl Peer {
    /// A datagram that arrived at the socket bound to `socket`.
    pub fn receive(&mut self, now: Instant, socket: SocketAddr, from: SocketAddr, data: &[u8]) {
        if self.closed {
            return;
        }
        self.traffic.bytes_received += data.len() as u64;
        self.traffic.packets_received += 1;
        let result = match self.gatherer.receive(now, socket, from, data) {
            None => engine::receive(&mut self.rtc, now, from, socket, data),
            Some(Some(Found::Data { relay, peer, data })) => {
                engine::receive(&mut self.rtc, now, peer, relay, &data)
            }
            Some(Some(found)) => {
                self.found_address(found);
                Ok(())
            }
            Some(None) => Ok(()),
        };
        if let Err(error) = result {
            self.fail(&error);
        }
        self.pump(now);
    }

    /// Lets time pass. Due when [`Output::next`] says.
    pub fn step(&mut self, now: Instant) {
        if self.closed {
            return;
        }
        if let Err(error) = self.rtc.handle_input(Input::Timeout(now)) {
            self.fail(&error);
        }
        self.pump(now);
    }

    fn fail(&mut self, _reason: &str0m::RtcError) {
        self.rtc.disconnect();
        self.dtls = state::Dtls::Failed;
        self.channels.close_all(&mut self.events);
        self.events.push(Event::State);
    }

    pub(super) fn pump(&mut self, now: Instant) {
        if self.closed {
            return;
        }
        self.gatherer.step(now, &mut self.datagrams);
        let mut next;
        loop {
            next = self.drain(now);
            if !self.channels.flush(&mut self.rtc, &mut self.events) {
                break;
            }
        }
        self.check_gathering();
        self.check_patience(now);
        self.check_needed();
        let patience = self.searching.map(|since| since + PATIENCE);
        for due in [self.gatherer.next_step(), patience].into_iter().flatten() {
            next = Some(next.map_or(due, |next: Instant| next.min(due)));
        }
        self.next = next;
    }

    fn check_patience(&mut self, now: Instant) {
        if self.searching.is_some_and(|since| now >= since + PATIENCE) {
            self.searching = None;
            self.ice = state::Ice::Failed;
            self.events.push(Event::State);
        }
    }

    fn drain(&mut self, now: Instant) -> Option<Instant> {
        while self.rtc.is_alive() {
            match self.rtc.poll_output() {
                Ok(Step::Timeout(next)) => return Some(next),
                Ok(Step::Transmit(datagram)) => {
                    self.traffic.bytes_sent += datagram.contents.len() as u64;
                    self.traffic.packets_sent += 1;
                    // Checks try every path; everything else takes the selected one.
                    let path = Some((datagram.source, datagram.destination));
                    let is_check = datagram.contents.first().is_none_or(|first| *first < 4);
                    if !is_check && self.path != path {
                        self.path = path;
                        self.events.push(Event::State);
                    }
                    let relayed = self.gatherer.relay(
                        now,
                        datagram.source,
                        datagram.destination,
                        &datagram.contents,
                        &mut self.datagrams,
                    );
                    if !relayed {
                        self.datagrams.push(Datagram {
                            socket: datagram.source,
                            to: datagram.destination,
                            data: datagram.contents.to_vec(),
                        });
                    }
                }
                Ok(Step::Event(event)) => self.handle(now, event),
                Err(error) => self.fail(&error),
            }
        }
        None
    }

    fn handle(&mut self, now: Instant, event: Inner) {
        match event {
            Inner::Connected => {
                self.dtls = state::Dtls::Connected;
                self.events.push(Event::State);
            }
            Inner::IceConnectionStateChange(ice) => {
                // Before the agreement there is nothing to check yet.
                if self.remote_user.is_none() {
                    return;
                }
                self.ice = match ice {
                    IceConnectionState::New | IceConnectionState::Checking => state::Ice::Checking,
                    IceConnectionState::Connected => state::Ice::Connected,
                    IceConnectionState::Completed => state::Ice::Completed,
                    IceConnectionState::Disconnected => state::Ice::Disconnected,
                };
                self.searching = match self.ice {
                    state::Ice::Connected | state::Ice::Completed => None,
                    _ => self.searching.or(Some(now)),
                };
                self.events.push(Event::State);
            }
            Inner::ChannelOpen(channel, _) => {
                self.channels
                    .opened(&mut self.rtc, channel, &mut self.events);
            }
            Inner::ChannelData(message) => {
                if let Some(channel) = self.channels.number(message.id) {
                    self.traffic.messages_received += 1;
                    self.events.push(Event::ChannelMessage {
                        channel,
                        binary: message.binary,
                        data: message.data,
                    });
                }
            }
            Inner::ChannelClose(channel) => self.channels.closed(channel, &mut self.events),
            Inner::MediaData(media) => {
                if let Some(transceiver) = self.transceiver_of(media.mid) {
                    self.traffic.frames_received += 1;
                    self.events.push(Event::Frame(MediaFrame {
                        transceiver,
                        codec: media.params.spec().codec.to_string(),
                        ticks: media.time.numer(),
                        clock: media.time.frequency().get(),
                        contiguous: media.contiguous,
                        data: media.data,
                    }));
                }
            }
            Inner::EgressBitrateEstimate(BweKind::Twcc { estimate, .. }) => {
                self.available = estimate.as_u64().try_into().unwrap_or(u32::MAX);
            }
            Inner::KeyframeRequest(request) => {
                if let Some(transceiver) = self.transceiver_of(request.mid) {
                    self.events.push(Event::KeyFrameWanted { transceiver });
                }
            }
            // The other side hung up. Its silence then shows as a lost path.
            Inner::Closed => {
                self.dtls = state::Dtls::Closed;
                self.ice = state::Ice::Disconnected;
                self.searching = Some(now);
                self.channels.close_all(&mut self.events);
                self.events.push(Event::State);
            }
            _ => {}
        }
    }

    fn transceiver_of(&self, mid: str0m::media::Mid) -> Option<u32> {
        self.negotiator
            .transceivers
            .iter()
            .find(|transceiver| {
                transceiver
                    .mid
                    .as_deref()
                    .is_some_and(|own| str0m::media::Mid::from(own) == mid)
            })
            .map(|transceiver| transceiver.id)
    }
}
