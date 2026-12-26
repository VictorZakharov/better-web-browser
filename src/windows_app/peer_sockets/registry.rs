//! The connections of one tab. Each has a thread that carries out its commands in order, so that
//! neither the window nor another connection waits for the network.

use super::socket::Socket;
use super::{interfaces, mdns};
use better_web_browser::fetch::RequestClient;
use better_web_browser::renderer_process::PeerSocketSink;
use better_web_browser::renderer_protocol::{
    DocumentId, PeerSocket, PeerSocketCommand, PeerSocketEvent, PeerSocketOperation,
};
use std::collections::HashMap;
use std::net::{IpAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};

const MAX_CONNECTIONS_PER_DOCUMENT: usize = 64;
const MAX_CONNECTIONS: usize = 128;
const MAX_LOOKUPS: usize = 16;
/// Batches of datagrams that may wait while the network is slow.
const QUEUE: usize = 256;

static CONNECTIONS: AtomicUsize = AtomicUsize::new(0);
static LOOKUPS: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Debug)]
pub(super) struct Policy {
    pub loopback: bool,
    pub hide_addresses: bool,
}

/// A place under one of the limits above, given back when dropped.
struct Permit(&'static AtomicUsize);

impl Permit {
    fn take(counter: &'static AtomicUsize, limit: usize) -> Option<Self> {
        counter
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (count < limit).then_some(count + 1)
            })
            .ok()
            .map(|_| Self(counter))
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

struct Entry {
    client: RequestClient,
    commands: mpsc::SyncSender<(PeerSocketOperation, Policy)>,
    closed: Arc<AtomicBool>,
}

impl Drop for Entry {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
    }
}

#[derive(Clone, Default)]
pub(in crate::windows_app) struct PeerSockets {
    entries: Arc<Mutex<HashMap<(DocumentId, u32), Entry>>>,
}

impl PeerSockets {
    fn entries(&self) -> MutexGuard<'_, HashMap<(DocumentId, u32), Entry>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(in crate::windows_app) fn close_all(&self) {
        self.entries().clear();
    }

    pub(super) fn command(&self, command: PeerSocketCommand, policy: Policy, sink: PeerSocketSink) {
        let key = (command.document, command.connection);
        let mut entries = self.entries();
        if let Some(entry) = entries.get(&key) {
            if entry.client != command.client {
                return;
            }
            if command.operation == PeerSocketOperation::Close {
                // The worker still sends what came before, such as the farewell.
                entries.remove(&key);
            } else {
                let _ = entry.commands.try_send((command.operation, policy));
            }
            return;
        }
        if !matches!(
            command.operation,
            PeerSocketOperation::Open | PeerSocketOperation::Resolve { .. }
        ) {
            return;
        }
        let own = entries
            .keys()
            .filter(|(document, _)| *document == command.document);
        let permit = (own.count() < MAX_CONNECTIONS_PER_DOCUMENT)
            .then(|| Permit::take(&CONNECTIONS, MAX_CONNECTIONS))
            .flatten();
        let Some(permit) = permit else {
            refuse(command.connection, &command.operation, &sink);
            return;
        };
        let (commands, receiver) = mpsc::sync_channel(QUEUE);
        let closed = Arc::new(AtomicBool::new(false));
        let worker = Worker {
            connection: command.connection,
            sink,
            closed: Arc::clone(&closed),
            sockets: Vec::new(),
            names: Vec::new(),
            _permit: permit,
        };
        let started = std::thread::Builder::new()
            .name("peer-connection".into())
            .spawn(move || worker.run(&receiver));
        if started.is_err() {
            return;
        }
        let _ = commands.try_send((command.operation, policy));
        entries.insert(
            key,
            Entry {
                client: command.client,
                commands,
                closed,
            },
        );
    }
}

/// Lets the page go on without what it asked for.
fn refuse(connection: u32, operation: &PeerSocketOperation, sink: &PeerSocketSink) {
    let event = match operation {
        PeerSocketOperation::Open => PeerSocketEvent::Opened(Vec::new()),
        PeerSocketOperation::Resolve { request, .. } => PeerSocketEvent::Resolved {
            request: *request,
            addresses: Vec::new(),
        },
        PeerSocketOperation::Send(_) | PeerSocketOperation::Close => return,
    };
    let _ = sink.try_send(connection, event);
}

struct Worker {
    connection: u32,
    sink: PeerSocketSink,
    closed: Arc<AtomicBool>,
    sockets: Vec<Socket>,
    names: Vec<mdns::Name>,
    _permit: Permit,
}

impl Worker {
    fn run(mut self, commands: &mpsc::Receiver<(PeerSocketOperation, Policy)>) {
        while let Ok((operation, policy)) = commands.recv() {
            match operation {
                PeerSocketOperation::Open => self.open(policy),
                PeerSocketOperation::Resolve { request, host } => self.resolve(request, host),
                PeerSocketOperation::Send(datagrams) => {
                    for datagram in &datagrams {
                        let socket = self
                            .sockets
                            .iter()
                            .find(|socket| socket.address == datagram.socket);
                        if let Some(socket) = socket {
                            socket.send(datagram);
                        }
                    }
                }
                PeerSocketOperation::Close => break,
            }
        }
        self.closed.store(true, Ordering::Release);
    }

    fn open(&mut self, policy: Policy) {
        if self.sockets.is_empty() {
            self.sockets = interfaces::addresses(policy.loopback)
                .into_iter()
                .filter_map(|ip| Socket::open(ip, self.connection, &self.sink, &self.closed).ok())
                .collect();
            if policy.hide_addresses {
                self.names = self
                    .sockets
                    .iter()
                    .map(|socket| mdns::Name::publish(socket.address.ip()))
                    .collect();
            }
        }
        let opened = self
            .sockets
            .iter()
            .enumerate()
            .map(|(index, socket)| PeerSocket {
                address: socket.address,
                name: self.names.get(index).map(|name| name.text().to_owned()),
            });
        let event = PeerSocketEvent::Opened(opened.collect());
        let _ = self.sink.try_send(self.connection, event);
    }

    /// On a thread of its own, because a name that nobody knows takes seconds.
    fn resolve(&self, request: u32, host: String) {
        let (sink, connection) = (self.sink.clone(), self.connection);
        let operation = PeerSocketOperation::Resolve {
            request,
            host: String::new(),
        };
        let Some(permit) = Permit::take(&LOOKUPS, MAX_LOOKUPS) else {
            return refuse(connection, &operation, &sink);
        };
        let lookup = move || {
            let _permit = permit;
            let event = PeerSocketEvent::Resolved {
                request,
                addresses: addresses(&host),
            };
            let _ = sink.try_send(connection, event);
        };
        let _ = std::thread::Builder::new()
            .name("peer-lookup".into())
            .spawn(lookup);
    }
}

fn addresses(host: &str) -> Vec<IpAddr> {
    if let Some(own) = mdns::published(host) {
        return vec![own];
    }
    let mut found: Vec<IpAddr> = (host, 0)
        .to_socket_addrs()
        .map(|addresses| addresses.map(|address| address.ip()).collect())
        .unwrap_or_default();
    found.dedup();
    found.truncate(8);
    found
}
