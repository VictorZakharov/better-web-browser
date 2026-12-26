//! Candidates: where this side can be reached, and where the other side says it can be.

use super::*;
use crate::gather::Found;
use crate::jsep::{Agreement, Applied};
use std::net::IpAddr;
use str0m::Candidate;

#[derive(Clone, Debug)]
pub(super) struct RemoteCandidate {
    user: Option<String>,
    /// As the page passed it, with a host name if it had one.
    text: String,
    mid: Option<String>,
    resolved: Option<Candidate>,
    used: bool,
}

const MAX_REMOTE_CANDIDATES: usize = 256;

impl Peer {
    /// Starts a generation of candidates.
    pub(super) fn gather(&mut self, now: Instant) {
        self.gathering = state::Gathering::Running;
        self.events.push(Event::State);
        if self.sockets.is_empty() {
            if !self.opening {
                self.opening = true;
                self.requests.push(Request::OpenSockets);
            }
            return;
        }
        self.gather_from_sockets(now);
    }

    /// The owner's sockets: the address each one sends from, and the name that hides it.
    pub fn sockets_opened(&mut self, now: Instant, sockets: Vec<(SocketAddr, Option<String>)>) {
        if self.closed || !std::mem::take(&mut self.opening) {
            return;
        }
        self.sockets = sockets
            .into_iter()
            .map(|(address, name)| Socket { address, name })
            .collect();
        self.gather_from_sockets(now);
        self.pump(now);
    }

    fn gather_from_sockets(&mut self, now: Instant) {
        for socket in self.sockets.clone() {
            // The connection knows every address, also those that `relay` keeps from the other
            // side: their checks would find it anyway only if it were told, so they stay out.
            if !self.configuration.relay_only
                && let Ok(candidate) = Candidate::host(socket.address, "udp")
            {
                self.found(candidate, socket.name.as_deref());
            }
        }
        let known: Vec<_> = self.gatherer.relays().collect();
        for (socket, relay) in known {
            self.found_relay(socket, relay);
        }
        for index in 0..self.configuration.servers.len() {
            let server = &self.configuration.servers[index];
            if !server.usable || (self.configuration.relay_only && !server.relay) {
                continue;
            }
            match server.host.parse::<IpAddr>() {
                Ok(ip) => self.ask_server(now, index, ip),
                Err(_) => {
                    let host = server.host.clone();
                    self.look_up(host, Lookup::Server(index));
                }
            }
        }
    }

    fn look_up(&mut self, host: String, lookup: Lookup) {
        self.next_lookup += 1;
        self.lookups.insert(self.next_lookup, lookup);
        self.requests.push(Request::Resolve {
            id: self.next_lookup,
            host,
        });
    }

    fn ask_server(&mut self, now: Instant, index: usize, ip: IpAddr) {
        let Some(server) = self.configuration.servers.get(index) else {
            return;
        };
        let address = SocketAddr::new(ip, server.port);
        for socket in &self.sockets {
            self.gatherer.ask(now, socket.address, address, server);
        }
    }

    pub fn resolved(&mut self, now: Instant, id: u32, addresses: &[IpAddr]) {
        if self.closed {
            return;
        }
        match self.lookups.remove(&id) {
            Some(Lookup::Server(index)) => {
                for family in [IpAddr::is_ipv4, IpAddr::is_ipv6] {
                    if let Some(ip) = addresses.iter().find(|ip| family(ip)) {
                        self.ask_server(now, index, *ip);
                    }
                }
            }
            Some(Lookup::Candidate { user, text }) => {
                // https://www.rfc-editor.org/rfc/rfc8839#section-5.1: a name with several
                // addresses is not usable, but one per family does no harm.
                if let Some(ip) = addresses.first()
                    && let Some(candidate) = with_address(&text, *ip)
                {
                    for known in &mut self.remote_candidates {
                        if known.text == text && known.user == user {
                            known.resolved = Some(candidate.clone());
                        }
                    }
                    self.use_remote_candidates();
                }
            }
            None => {}
        }
        self.pump(now);
    }

    pub(super) fn found_address(&mut self, found: Found) {
        match found {
            Found::Reflexive { socket, seen } => {
                // Without a translator in between it is the host candidate again.
                if seen != socket
                    && let Ok(candidate) = Candidate::server_reflexive(seen, socket, "udp")
                {
                    self.found(candidate, None);
                }
            }
            Found::Relayed { socket, relay } => self.found_relay(socket, relay),
            Found::Data { .. } => unreachable!("handled where it arrives"),
        }
    }

    fn found_relay(&mut self, socket: SocketAddr, relay: SocketAddr) {
        if let Ok(candidate) = Candidate::relayed(relay, socket, "udp") {
            self.found(candidate, None);
        }
    }

    fn found(&mut self, candidate: Candidate, name: Option<&str>) {
        let user = self.negotiator.credentials().0.clone();
        let text = self
            .rtc
            .add_local_candidate(candidate.clone())
            .unwrap_or(&candidate)
            .to_sdp_string();
        let mut fields: Vec<&str> = text
            .trim_start_matches("a=")
            .trim_end()
            .split(' ')
            .collect();
        if let (Some(name), Some(address)) = (name, fields.get_mut(4)) {
            *address = name;
        }
        if let Some(at) = fields.iter().position(|field| *field == "ufrag") {
            fields.drain(at..(at + 2).min(fields.len()));
        }
        let text = fields.join(" ");
        if self.negotiator.candidates.contains(&text) {
            return;
        }
        self.negotiator.candidates.push(text.clone());
        self.announce(format!("{text} generation 0 ufrag {user}"), user);
    }

    fn announce(&mut self, candidate: String, user: String) {
        if let Some((mid, index)) = self.negotiator.candidate_section() {
            self.events.push(Event::Candidate {
                candidate,
                mid,
                index,
                user,
            });
        }
    }

    /// Ends the generation once every server has answered or been given up.
    pub(super) fn check_gathering(&mut self) {
        let waiting = self
            .lookups
            .values()
            .any(|lookup| matches!(lookup, Lookup::Server(_)));
        if self.gathering != state::Gathering::Running
            || self.opening
            || waiting
            || self.gatherer.is_busy()
        {
            return;
        }
        self.gathering = state::Gathering::Complete;
        self.negotiator.candidates_complete = true;
        self.announce(String::new(), self.negotiator.credentials().0.clone());
        self.events.push(Event::State);
    }

    /// `addIceCandidate`. An empty text says that the other side has no more.
    /// https://www.w3.org/TR/webrtc/#dom-peerconnection-addicecandidate
    pub fn add_candidate(
        &mut self,
        now: Instant,
        text: &str,
        mid: Option<&str>,
        index: Option<usize>,
        user: Option<&str>,
    ) -> Result<()> {
        self.open()?;
        let Some(remote) = self.negotiator.remote() else {
            return Err(Error::new(
                ErrorKind::InvalidState,
                "there is no remote description yet",
            ));
        };
        let sections = &remote.description.sections;
        let failed = |reason: &str| Err(Error::new(ErrorKind::Operation, reason));
        let section = match (mid, index) {
            (Some(mid), _) => remote.description.section(mid),
            (None, Some(index)) => sections.get(index),
            (None, None) if text.is_empty() => sections.first(),
            (None, None) => None,
        };
        let Some(section) = section else {
            return failed("the candidate belongs to no section");
        };
        let named = text
            .split_whitespace()
            .skip_while(|field| *field != "ufrag")
            .nth(1);
        let user = user.or(named);
        if user.is_some_and(|user| user != section.transport.ice_user) {
            return failed("the candidate is not of the current generation");
        }
        if text.is_empty() {
            return Ok(());
        }
        let user = section.transport.ice_user.clone();
        let mid = section.mid.clone();
        let text = text.trim().trim_start_matches("a=").to_owned();
        if !is_candidate(&text) {
            return failed("the candidate cannot be read");
        }
        self.add_remote(text, Some(user), Some(mid));
        self.use_remote_candidates();
        self.pump(now);
        Ok(())
    }

    pub(super) fn add_described_candidates(&mut self) {
        let Some(remote) = self.negotiator.remote() else {
            return;
        };
        let found: Vec<_> = remote
            .description
            .sections
            .iter()
            .flat_map(|section| {
                section
                    .candidates
                    .iter()
                    .map(|text| (text.clone(), section.transport.ice_user.clone()))
            })
            .filter(|(text, _)| is_candidate(text))
            .collect();
        for (text, user) in found {
            self.add_remote(text, Some(user), None);
        }
        self.use_remote_candidates();
    }

    fn add_remote(&mut self, text: String, user: Option<String>, mid: Option<String>) {
        let known = self
            .remote_candidates
            .iter()
            .any(|known| known.text == text && known.user == user);
        if known || self.remote_candidates.len() >= MAX_REMOTE_CANDIDATES {
            return;
        }
        let address = text
            .split_whitespace()
            .nth(4)
            .unwrap_or_default()
            .to_owned();
        let resolved = match address.parse::<IpAddr>() {
            Ok(_) => Candidate::from_sdp_string(&text).ok(),
            Err(_) => {
                self.look_up(
                    address,
                    Lookup::Candidate {
                        user: user.clone(),
                        text: text.clone(),
                    },
                );
                None
            }
        };
        self.remote_candidates.push(RemoteCandidate {
            user,
            text,
            mid,
            resolved,
            used: false,
        });
    }

    /// The connection now has the other side's credentials.
    pub(super) fn follow_remote(&mut self, now: Instant, agreement: &Agreement) {
        let user = agreement
            .remote
            .transport()
            .map(|transport| transport.ice_user.clone());
        if user != self.remote_user {
            self.remote_user = user;
            self.searching = Some(now);
            for candidate in &mut self.remote_candidates {
                candidate.used = false;
            }
            self.ice = state::Ice::Checking;
            if self.dtls == state::Dtls::New {
                self.dtls = state::Dtls::Connecting;
            }
            self.events.push(Event::State);
        }
        self.use_remote_candidates();
    }

    fn use_remote_candidates(&mut self) {
        if self.remote_user.is_none() {
            return;
        }
        for candidate in &mut self.remote_candidates {
            if candidate.used || candidate.user != self.remote_user {
                continue;
            }
            if let Some(resolved) = &candidate.resolved {
                candidate.used = true;
                self.rtc.add_remote_candidate(resolved.clone());
            }
        }
    }

    /// A remote description, with the candidates that came after it.
    pub(super) fn remote_text(&self, applied: &Applied) -> String {
        let mut description = applied.description.clone();
        let mut added = false;
        for candidate in &self.remote_candidates {
            let section = candidate.mid.as_deref().and_then(|mid| {
                description
                    .sections
                    .iter_mut()
                    .find(|section| section.mid == mid)
            });
            if let Some(section) = section
                && candidate.user.as_ref() == Some(&section.transport.ice_user)
                && !section.candidates.contains(&candidate.text)
            {
                section.candidates.push(candidate.text.clone());
                added = true;
            }
        }
        if added {
            description.to_string()
        } else {
            applied.text.clone()
        }
    }
}

/// https://www.rfc-editor.org/rfc/rfc8839#section-5.1. Candidates for TCP are valid and never
/// used.
fn is_candidate(text: &str) -> bool {
    let fields: Vec<_> = text.split_whitespace().collect();
    fields.len() >= 8
        && fields[0].starts_with("candidate:")
        && fields[1].parse::<u16>().is_ok()
        && fields[3].parse::<u32>().is_ok()
        && fields[5].parse::<u16>().is_ok()
        && fields[6] == "typ"
        && matches!(fields[7], "host" | "srflx" | "prflx" | "relay")
        && fields[4].len() <= 255
}

fn with_address(text: &str, ip: IpAddr) -> Option<Candidate> {
    let mut fields: Vec<_> = text.split_whitespace().map(str::to_owned).collect();
    *fields.get_mut(4)? = ip.to_string();
    Candidate::from_sdp_string(&fields.join(" ")).ok()
}
