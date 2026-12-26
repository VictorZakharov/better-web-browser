//! Names that stand for this computer's addresses. A page gets `<random>.local` and cannot learn
//! the address from it, while other computers in the same network can ask for it.
//!
//! https://datatracker.ietf.org/doc/html/draft-ietf-mmusic-mdns-ice-candidates
//! https://www.rfc-editor.org/rfc/rfc6762

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::os::windows::io::FromRawSocket;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use windows_sys::Win32::Networking::WinSock::{
    AF_INET, INVALID_SOCKET, IPPROTO_UDP, SO_REUSEADDR, SOCK_DGRAM, SOCKADDR, SOCKADDR_IN,
    SOL_SOCKET, WSA_FLAG_NO_HANDLE_INHERIT, WSA_FLAG_OVERLAPPED, WSASocketW, bind, setsockopt,
};

const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const PORT: u16 = 5353;
const TYPE_A: u16 = 1;
const TYPE_AAAA: u16 = 28;
const TYPE_ANY: u16 = 255;
const SECONDS_TO_LIVE: u32 = 120;

#[derive(Default)]
struct Published {
    names: HashMap<String, IpAddr>,
    answering: bool,
}

static PUBLISHED: Mutex<Option<Published>> = Mutex::new(None);

fn published_names() -> MutexGuard<'static, Option<Published>> {
    PUBLISHED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The address behind one of our own names, which needs no question to the network.
pub(super) fn published(name: &str) -> Option<IpAddr> {
    let name = name.to_ascii_lowercase();
    published_names().as_ref()?.names.get(&name).copied()
}

/// A name that is known as long as this lives.
#[derive(Debug)]
pub(super) struct Name(String);

impl Name {
    pub(super) fn publish(ip: IpAddr) -> Self {
        let text = random_name();
        let mut published = published_names();
        let published = published.get_or_insert_default();
        published.names.insert(text.clone(), ip);
        if !published.answering && !ip.is_loopback() {
            let started = std::thread::Builder::new()
                .name("mdns".into())
                .spawn(answer_questions);
            published.answering = started.is_ok();
        }
        Self(text)
    }

    pub(super) fn text(&self) -> &str {
        &self.0
    }
}

impl Drop for Name {
    fn drop(&mut self) {
        if let Some(published) = published_names().as_mut() {
            published.names.remove(&self.0);
        }
    }
}

/// A version 4 UUID.
fn random_name() -> String {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).expect("the system supplies random numbers");
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let mut text = String::with_capacity(42);
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            text.push('-');
        }
        text.push_str(&format!("{byte:02x}"));
    }
    text + ".local"
}

/// Runs until no name is left.
fn answer_questions() {
    let mut socket = None;
    loop {
        {
            let mut published = published_names();
            let Some(published) = published.as_mut() else {
                return;
            };
            if published.names.is_empty() {
                published.answering = false;
                return;
            }
        }
        // Windows' own resolver shares the port. A failure may pass with a network change.
        let Some(open) = socket.as_ref() else {
            socket = shared_socket().ok();
            if socket.is_none() {
                std::thread::sleep(Duration::from_secs(2));
            }
            continue;
        };
        let mut buffer = [0; 1500];
        let Ok((length, from)) = open.recv_from(&mut buffer) else {
            continue;
        };
        for question in questions(&buffer[..length]) {
            let Some(ip) = published(&question.name) else {
                continue;
            };
            let direct = from.port() != PORT;
            if let Some(answer) = answer(&question, ip, direct) {
                let to = if direct {
                    from
                } else {
                    SocketAddr::V4(SocketAddrV4::new(GROUP, PORT))
                };
                let _ = open.send_to(&answer, to);
            }
        }
    }
}

fn shared_socket() -> std::io::Result<UdpSocket> {
    let failed = std::io::Error::last_os_error;
    let address = SOCKADDR_IN {
        sin_family: AF_INET,
        sin_port: PORT.to_be(),
        ..Default::default()
    };
    let shared = 1_i32;
    // Windows' sockets start with the first one that the standard library opens.
    drop(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?);
    // SAFETY: The arguments are constants, and the socket has no other owner.
    let socket = unsafe {
        let socket = WSASocketW(
            i32::from(AF_INET),
            SOCK_DGRAM,
            IPPROTO_UDP,
            std::ptr::null(),
            0,
            WSA_FLAG_OVERLAPPED | WSA_FLAG_NO_HANDLE_INHERIT,
        );
        if socket == INVALID_SOCKET {
            return Err(failed());
        }
        UdpSocket::from_raw_socket(socket as _)
    };
    use std::os::windows::io::AsRawSocket;
    let raw = socket.as_raw_socket() as _;
    // SAFETY: Both structures live through the calls, and their sizes are their own.
    unsafe {
        if setsockopt(
            raw,
            SOL_SOCKET,
            SO_REUSEADDR,
            (&raw const shared).cast(),
            size_of::<i32>() as i32,
        ) != 0
            || bind(
                raw,
                (&raw const address).cast::<SOCKADDR>(),
                size_of::<SOCKADDR_IN>() as i32,
            ) != 0
        {
            return Err(failed());
        }
    }
    socket.join_multicast_v4(&GROUP, &Ipv4Addr::UNSPECIFIED)?;
    socket.set_read_timeout(Some(Duration::from_secs(1)))?;
    Ok(socket)
}

#[derive(Debug, PartialEq, Eq)]
struct Question {
    id: u16,
    name: String,
    kind: u16,
}

/// The questions of a query, as far as they can be read.
fn questions(data: &[u8]) -> Vec<Question> {
    let number = |at: usize| Some(u16::from_be_bytes([*data.get(at)?, *data.get(at + 1)?]));
    let (Some(id), Some(flags), Some(count)) = (number(0), number(2), number(4)) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut at = 12;
    if flags & 0x8000 != 0 {
        return found;
    }
    for _ in 0..count.min(32) {
        let mut labels = Vec::new();
        loop {
            // A pointer to an earlier name never comes first, and ours are asked for alone.
            let label = match data.get(at) {
                Some(0) => break,
                Some(length @ 1..=63) => data.get(at + 1..at + 1 + usize::from(*length)),
                _ => return found,
            };
            let Some(label) = label else { return found };
            labels.push(String::from_utf8_lossy(label).into_owned());
            at += label.len() + 1;
        }
        let (Some(kind), Some(_class)) = (number(at + 1), number(at + 3)) else {
            return found;
        };
        found.push(Question {
            id,
            name: labels.join("."),
            kind,
        });
        at += 5;
    }
    found
}

/// The answer to all, or in the form of ordinary DNS to someone who does not listen to the group.
/// https://www.rfc-editor.org/rfc/rfc6762#section-6.7
fn answer(question: &Question, ip: IpAddr, direct: bool) -> Option<Vec<u8>> {
    let (kind, address) = match ip {
        IpAddr::V4(ip) => (TYPE_A, ip.octets().to_vec()),
        IpAddr::V6(ip) => (TYPE_AAAA, ip.octets().to_vec()),
    };
    if question.kind != kind && question.kind != TYPE_ANY {
        return None;
    }
    let mut name = Vec::new();
    for label in question.name.split('.') {
        name.push(label.len() as u8);
        name.extend(label.as_bytes());
    }
    name.push(0);
    let mut data = Vec::new();
    let id = if direct { question.id } else { 0 };
    for number in [id, 0x8400, u16::from(direct), 1, 0, 0] {
        data.extend(number.to_be_bytes());
    }
    if direct {
        data.extend(&name);
        data.extend(question.kind.to_be_bytes());
        data.extend(1_u16.to_be_bytes());
    }
    data.extend(&name);
    data.extend(kind.to_be_bytes());
    // The top bit says that this is the only address, which plain DNS does not know.
    data.extend((if direct { 1_u16 } else { 0x8001 }).to_be_bytes());
    data.extend((if direct { 10 } else { SECONDS_TO_LIVE }).to_be_bytes());
    data.extend((address.len() as u16).to_be_bytes());
    data.extend(address);
    Some(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_known_until_it_is_dropped() {
        let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let name = Name::publish(ip);
        let text = name.text().to_owned();
        assert!(text.ends_with(".local") && text.len() == 42);
        assert_eq!(published(&text.to_uppercase()), Some(ip));
        drop(name);
        assert_eq!(published(&text), None);
    }

    #[test]
    fn questions_are_read_and_answered() {
        let mut query = vec![0, 9, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        query.extend(b"\x02ab\x05local\x00\x00\x01\x80\x01");
        let read = questions(&query);
        let expected = Question {
            id: 9,
            name: "ab.local".into(),
            kind: TYPE_A,
        };
        assert_eq!(read, [expected]);
        let ip = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1));
        let all = answer(&read[0], ip, false).unwrap();
        assert_eq!(all[..12], [0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0]);
        assert!(all.ends_with(&[0, 0, 0, 120, 0, 4, 192, 0, 2, 1]));
        assert!(answer(&read[0], ip, true).unwrap().starts_with(&[0, 9]));
        assert!(answer(&read[0], IpAddr::V6(1.into()), false).is_none());
        for length in 0..query.len() {
            assert!(questions(&query[..length]).is_empty());
        }
    }
}
