//! Decides which datagrams may leave.

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

const COOKIE: [u8; 4] = [0x21, 0x12, 0xa4, 0x42];
type Transaction = [u8; 12];

/// Checks on their way to one address. ICE repeats one a few times before it gives up.
const MAX_OPEN_CHECKS: usize = 8;
/// Candidates come from the page, so it could name any number of addresses.
const MAX_ADDRESSES: usize = 512;
/// Checks to addresses that have not answered, in one second.
const MAX_CHECKS: u32 = 200;

#[derive(Debug, Default)]
struct Remote {
    answered: bool,
    checks: VecDeque<Transaction>,
}

#[derive(Debug, Default)]
pub(super) struct Guard {
    remotes: HashMap<SocketAddr, Remote>,
    second: Option<Instant>,
    checks: u32,
}

/// The kind of a STUN message and its transaction.
/// https://www.rfc-editor.org/rfc/rfc8489#section-5
fn stun(data: &[u8]) -> Option<(u16, Transaction)> {
    let kind = u16::from_be_bytes([*data.first()?, *data.get(1)?]);
    let length = usize::from(u16::from_be_bytes([*data.get(2)?, *data.get(3)?]));
    let transaction = data.get(8..20)?.try_into().ok()?;
    (kind & 0xc000 == 0 && data[4..8] == COOKIE && data.len() == length + 20)
        .then_some((kind, transaction))
}

fn is_response(kind: u16) -> bool {
    kind & 0x0100 != 0
}

/// Whether a connection may go to this address at all.
pub(super) fn is_reachable(from: IpAddr, to: SocketAddr) -> bool {
    let ip = to.ip().to_canonical();
    let port = to.port();
    // Services of the system live below 1024. DNS, HTTP and HTTPS ports pass more firewalls, so
    // TURN servers use them.
    if port < 1024 && !matches!(port, 53 | 80 | 443) {
        return false;
    }
    if ip.is_multicast() || ip.is_unspecified() {
        return false;
    }
    if let IpAddr::V4(ip) = ip
        && (ip.is_broadcast() || ip.octets()[0] == 0)
    {
        return false;
    }
    // Local services trust the computer they run on.
    from.is_ipv4() == ip.is_ipv4() && ip.is_loopback() == from.is_loopback()
}

impl Guard {
    /// Whether `data` may go to `to` now.
    pub(super) fn admit(&mut self, now: Instant, to: SocketAddr, data: &[u8]) -> bool {
        if self.remotes.get(&to).is_some_and(|remote| remote.answered) {
            return true;
        }
        let Some((kind, transaction)) = stun(data) else {
            return false;
        };
        if self
            .second
            .is_none_or(|second| now.duration_since(second) >= Duration::from_secs(1))
        {
            self.second = Some(now);
            self.checks = 0;
        }
        if self.checks >= MAX_CHECKS
            || (self.remotes.len() >= MAX_ADDRESSES && !self.remotes.contains_key(&to))
        {
            return false;
        }
        self.checks += 1;
        let remote = self.remotes.entry(to).or_default();
        if !is_response(kind) && !remote.checks.contains(&transaction) {
            if remote.checks.len() == MAX_OPEN_CHECKS {
                remote.checks.pop_front();
            }
            remote.checks.push_back(transaction);
        }
        true
    }

    /// Something arrived. An answer to one of our checks opens the way to its sender.
    pub(super) fn received(&mut self, from: SocketAddr, data: &[u8]) {
        let Some(remote) = self
            .remotes
            .get_mut(&from)
            .filter(|remote| !remote.answered)
        else {
            return;
        };
        if let Some((kind, transaction)) = stun(data)
            && is_response(kind)
            && remote.checks.contains(&transaction)
        {
            remote.answered = true;
            remote.checks = VecDeque::new();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(kind: u16, transaction: u8) -> Vec<u8> {
        let mut data = kind.to_be_bytes().to_vec();
        data.extend([0, 0]);
        data.extend(COOKIE);
        data.extend([transaction; 12]);
        data
    }

    fn address(text: &str) -> SocketAddr {
        text.parse().unwrap()
    }

    #[test]
    fn data_flows_only_after_the_other_side_answered() {
        let (mut guard, now) = (Guard::default(), Instant::now());
        let peer = address("192.0.2.1:5000");
        assert!(!guard.admit(now, peer, b"\x16\xfe\xfd data"));
        assert!(guard.admit(now, peer, &message(1, 7)));
        guard.received(peer, &message(0x0101, 8));
        guard.received(address("192.0.2.2:5000"), &message(0x0101, 7));
        guard.received(peer, &message(1, 7));
        assert!(!guard.admit(now, peer, b"\x16\xfe\xfd data"));
        guard.received(peer, &message(0x0101, 7));
        assert!(guard.admit(now, peer, b"\x16\xfe\xfd data"));
        assert!(!guard.admit(now, address("192.0.2.1:5001"), b"data"));
    }

    #[test]
    fn checks_are_limited_until_someone_answers() {
        let (mut guard, now) = (Guard::default(), Instant::now());
        let peer = address("192.0.2.1:5000");
        let sent = (0..1000).filter(|_| guard.admit(now, peer, &message(1, 1)));
        assert_eq!(sent.count(), MAX_CHECKS as usize);
        assert!(guard.admit(now + Duration::from_secs(1), peer, &message(1, 1)));
    }

    #[test]
    fn some_places_are_never_reached() {
        let from = "192.0.2.9".parse().unwrap();
        for refused in [
            "192.0.2.1:22",
            "192.0.2.1:0",
            "224.0.0.251:5353",
            "255.255.255.255:5000",
            "0.0.0.0:5000",
            "127.0.0.1:5000",
            "[2001:db8::1]:5000",
        ] {
            assert!(!is_reachable(from, address(refused)), "{refused}");
        }
        assert!(is_reachable(from, address("192.0.2.1:443")));
        assert!(is_reachable(
            "127.0.0.1".parse().unwrap(),
            address("127.0.0.1:5000")
        ));
        assert!(!is_reachable(
            "::1".parse().unwrap(),
            address("[::ffff:127.0.0.1]:5000")
        ));
    }
}
