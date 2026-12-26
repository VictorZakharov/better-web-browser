//! Finds the addresses that other networks can reach: a STUN server says what a datagram looks
//! like from outside, and a TURN server relays.
//!
//! https://www.rfc-editor.org/rfc/rfc8445#section-5.1.1
//! https://www.rfc-editor.org/rfc/rfc8656

mod stun;
#[cfg(test)]
mod tests;
mod turn;

use self::stun::{Class, Message, Transaction};
use self::turn::Allocation;
use crate::error::{Error, ErrorKind, Result};
use crate::random_bytes;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use str0m::config::CryptoProvider;

/// A server from `RTCConfiguration.iceServers`, one per URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IceServer {
    pub relay: bool,
    pub host: String,
    pub port: u16,
    /// Breeze reaches servers over UDP only. Others are accepted and not used.
    pub usable: bool,
    pub user: String,
    pub password: String,
}

/// `stun:host[:port]` or `turn:host[:port][?transport=udp|tcp]`, and their TLS forms.
/// https://www.rfc-editor.org/rfc/rfc7064, https://www.rfc-editor.org/rfc/rfc7065
pub fn parse_server_url(url: &str) -> Result<IceServer> {
    server(url).ok_or_else(|| {
        Error::new(
            ErrorKind::Syntax,
            format!("{url:?} is not a STUN or TURN URL"),
        )
    })
}

fn server(url: &str) -> Option<IceServer> {
    let (scheme, rest) = url.split_once(':')?;
    let (relay, secure) = match &*scheme.to_ascii_lowercase() {
        "stun" => (false, false),
        "stuns" => (false, true),
        "turn" => (true, false),
        "turns" => (true, true),
        _ => return None,
    };
    let (address, tcp) = split_transport(rest, relay)?;
    let (host, port) = split_port(address)?;
    let port = match port {
        None if secure => 5349,
        None => 3478,
        Some(port) => port.parse().ok()?,
    };
    Some(IceServer {
        relay,
        host: host.into(),
        port,
        usable: !secure && !tcp,
        user: String::new(),
        password: String::new(),
    })
}

/// The address, and whether the query asks for TCP. Only a relay may have a query.
fn split_transport(rest: &str, relay: bool) -> Option<(&str, bool)> {
    let Some((address, query)) = rest.split_once('?') else {
        return Some((rest, false));
    };
    let transport = query.strip_prefix("transport=")?;
    (relay && matches!(transport, "udp" | "tcp")).then_some((address, transport == "tcp"))
}

/// The host, and the port if there is one. IPv6 addresses have brackets.
fn split_port(address: &str) -> Option<(&str, Option<&str>)> {
    let (host, port) = if let Some(literal) = address.strip_prefix('[') {
        let (host, port) = literal.split_once(']')?;
        host.parse::<std::net::Ipv6Addr>().ok()?;
        let port = if port.is_empty() {
            None
        } else {
            Some(port.strip_prefix(':')?)
        };
        (host, port)
    } else {
        match address.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (address, None),
        }
    };
    let valid =
        |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':');
    (!host.is_empty() && host.bytes().all(valid)).then_some((host, port))
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// How the socket looks from outside.
    Reflexive {
        socket: SocketAddr,
        seen: SocketAddr,
    },
    Relayed {
        socket: SocketAddr,
        relay: SocketAddr,
    },
    /// A datagram that came through a relay.
    Data {
        relay: SocketAddr,
        peer: SocketAddr,
        data: Vec<u8>,
    },
}

/// A datagram for `to`, sent from the socket bound to `socket`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Datagram {
    pub socket: SocketAddr,
    pub to: SocketAddr,
    pub data: Vec<u8>,
}

/// One question to a server, repeated until it is answered.
#[derive(Debug)]
struct Question {
    transaction: Transaction,
    message: Vec<u8>,
    due: Instant,
    pause: Duration,
    sent: u8,
}

const FIRST_PAUSE: Duration = Duration::from_millis(250);
const TRIES: u8 = 6;

impl Question {
    fn new(now: Instant, build: impl FnOnce(Transaction) -> Vec<u8>) -> Self {
        let transaction = random_bytes(12).try_into().expect("twelve bytes");
        Self {
            transaction,
            message: build(transaction),
            due: now,
            pause: FIRST_PAUSE,
            sent: 0,
        }
    }

    /// The message when it is time to send it (again), or whether to give up.
    fn step(&mut self, now: Instant) -> std::result::Result<Option<Vec<u8>>, ()> {
        if now < self.due {
            return Ok(None);
        }
        if self.sent == TRIES {
            return Err(());
        }
        self.sent += 1;
        self.due = now + self.pause;
        self.pause *= 2;
        Ok(Some(self.message.clone()))
    }
}

#[derive(Debug)]
enum Job {
    Reflexive(Question),
    Relay(Box<Allocation>),
}

#[derive(Debug)]
struct Task {
    socket: SocketAddr,
    server: SocketAddr,
    job: Job,
}

pub(crate) struct Gatherer {
    tasks: Vec<Task>,
    crypto: Arc<CryptoProvider>,
}

impl Gatherer {
    pub(crate) fn new(crypto: Arc<CryptoProvider>) -> Self {
        Self {
            tasks: Vec::new(),
            crypto,
        }
    }

    /// Asks `server` for an address of `socket`, unless they cannot talk.
    pub(crate) fn ask(
        &mut self,
        now: Instant,
        socket: SocketAddr,
        server: SocketAddr,
        config: &IceServer,
    ) {
        if socket.is_ipv4() != server.is_ipv4() {
            return;
        }
        let job = if config.relay {
            // One allocation for each server and socket is enough for every generation.
            let exists = self.tasks.iter().any(|task| {
                task.socket == socket && task.server == server && matches!(task.job, Job::Relay(_))
            });
            if exists {
                return;
            }
            Job::Relay(Box::new(Allocation::new(now, config)))
        } else {
            Job::Reflexive(Question::new(now, |transaction| {
                stun::Writer::new(stun::BINDING, Class::Request, transaction).finish()
            }))
        };
        self.tasks.push(Task {
            socket,
            server,
            job,
        });
    }

    /// Whether some server has not answered yet.
    pub(crate) fn is_busy(&self) -> bool {
        self.tasks.iter().any(|task| match &task.job {
            Job::Reflexive(_) => true,
            Job::Relay(allocation) => allocation.relay().is_none(),
        })
    }

    pub(crate) fn relays(&self) -> impl Iterator<Item = (SocketAddr, SocketAddr)> {
        self.tasks.iter().filter_map(|task| match &task.job {
            Job::Relay(allocation) => Some((task.socket, allocation.relay()?)),
            Job::Reflexive(_) => None,
        })
    }

    pub(crate) fn step(&mut self, now: Instant, out: &mut Vec<Datagram>) {
        let hmac = self.crypto.sha1_hmac_provider;
        self.tasks.retain_mut(|task| {
            let mut send = |data| {
                out.push(Datagram {
                    socket: task.socket,
                    to: task.server,
                    data,
                });
            };
            match &mut task.job {
                Job::Reflexive(question) => match question.step(now) {
                    Ok(message) => {
                        message.into_iter().for_each(send);
                        true
                    }
                    Err(()) => false,
                },
                Job::Relay(allocation) => allocation.step(now, hmac, &mut send),
            }
        });
    }

    pub(crate) fn next_step(&self) -> Option<Instant> {
        self.tasks
            .iter()
            .map(|task| match &task.job {
                Job::Reflexive(question) => question.due,
                Job::Relay(allocation) => allocation.next_step(),
            })
            .min()
    }

    /// Returns `None` when the datagram is not from a server, so it is the connection's.
    pub(crate) fn receive(
        &mut self,
        now: Instant,
        socket: SocketAddr,
        from: SocketAddr,
        data: &[u8],
    ) -> Option<Option<Found>> {
        let mut talking = self
            .tasks
            .iter()
            .any(|task| task.server == from && task.socket == socket);
        if !talking {
            return None;
        }
        let message = Message::parse(data)?;
        let mut found = None;
        let mut finished = None;
        talking = false;
        for (index, task) in self.tasks.iter_mut().enumerate() {
            if task.server != from || task.socket != socket {
                continue;
            }
            match &mut task.job {
                Job::Reflexive(question) if question.transaction == message.transaction => {
                    talking = true;
                    finished = Some(index);
                    if let (Class::Success, Some(seen)) = (message.class, message.mapped) {
                        found = Some(Found::Reflexive { socket, seen });
                    }
                    break;
                }
                Job::Reflexive(_) => {}
                Job::Relay(allocation) => {
                    if let Some(result) = allocation.receive(now, socket, &message) {
                        talking = true;
                        found = result;
                        break;
                    }
                }
            }
        }
        if let Some(index) = finished {
            self.tasks.remove(index);
        }
        talking.then_some(found)
    }

    /// Sends `data` to `peer` through the relay with that address.
    pub(crate) fn relay(
        &mut self,
        now: Instant,
        relay: SocketAddr,
        peer: SocketAddr,
        data: &[u8],
        out: &mut Vec<Datagram>,
    ) -> bool {
        for task in &mut self.tasks {
            if let Job::Relay(allocation) = &mut task.job
                && allocation.relay() == Some(relay)
            {
                out.push(Datagram {
                    socket: task.socket,
                    to: task.server,
                    data: allocation.wrap(now, peer, data),
                });
                return true;
            }
        }
        false
    }

    /// Gives relayed addresses back.
    pub(crate) fn close(&mut self, out: &mut Vec<Datagram>) {
        let hmac = self.crypto.sha1_hmac_provider;
        for task in self.tasks.drain(..) {
            if let Job::Relay(allocation) = task.job
                && let Some(data) = allocation.release(hmac)
            {
                out.push(Datagram {
                    socket: task.socket,
                    to: task.server,
                    data,
                });
            }
        }
    }
}
