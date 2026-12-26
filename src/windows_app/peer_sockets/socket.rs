//! One bound UDP socket and the thread that listens to it.

use super::guard::{Guard, is_reachable};
use better_web_browser::renderer_process::PeerSocketSink;
use better_web_browser::renderer_protocol::{
    MAX_PEER_DATAGRAM_BYTES, PeerDatagram, PeerSocketEvent,
};
use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a closed connection may keep its listener.
const PATIENCE: Duration = Duration::from_millis(500);
/// Datagrams that already wait go to the page together.
const BATCH: usize = 64;

pub(super) struct Socket {
    pub address: SocketAddr,
    socket: Arc<UdpSocket>,
    guard: Arc<Mutex<Guard>>,
}

impl Socket {
    pub(super) fn open(
        ip: IpAddr,
        connection: u32,
        sink: &PeerSocketSink,
        closed: &Arc<AtomicBool>,
    ) -> std::io::Result<Self> {
        let socket = Arc::new(UdpSocket::bind((ip, 0))?);
        socket.set_read_timeout(Some(PATIENCE))?;
        let address = socket.local_addr()?;
        let guard = Arc::new(Mutex::new(Guard::default()));
        let listener = Listener {
            address,
            connection,
            socket: Arc::clone(&socket),
            guard: Arc::clone(&guard),
            sink: sink.clone(),
            closed: Arc::clone(closed),
        };
        std::thread::Builder::new()
            .name("peer-socket".into())
            .spawn(move || listener.run())?;
        Ok(Self {
            address,
            socket,
            guard,
        })
    }

    /// What cannot leave is lost, as anywhere on the way.
    pub(super) fn send(&self, datagram: &PeerDatagram) {
        if !is_reachable(self.address.ip(), datagram.remote) {
            return;
        }
        let admitted = self
            .guard
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .admit(Instant::now(), datagram.remote, &datagram.data);
        if admitted {
            let _ = self.socket.send_to(&datagram.data, datagram.remote);
        }
    }
}

struct Listener {
    address: SocketAddr,
    connection: u32,
    socket: Arc<UdpSocket>,
    guard: Arc<Mutex<Guard>>,
    sink: PeerSocketSink,
    closed: Arc<AtomicBool>,
}

impl Listener {
    fn run(self) {
        let mut buffer = [0; MAX_PEER_DATAGRAM_BYTES + 1];
        while !self.closed.load(Ordering::Acquire) {
            let mut batch = Vec::new();
            match self.socket.recv_from(&mut buffer) {
                Ok((length, from)) => self.take(&buffer[..length], from, &mut batch),
                Err(error) if survives(error.kind()) => continue,
                Err(_) => return,
            }
            if self.socket.set_nonblocking(true).is_err() {
                return;
            }
            while batch.len() < BATCH {
                match self.socket.recv_from(&mut buffer) {
                    Ok((length, from)) => self.take(&buffer[..length], from, &mut batch),
                    Err(_) => break,
                }
            }
            if self.socket.set_nonblocking(false).is_err() {
                return;
            }
            if !batch.is_empty() {
                let event = PeerSocketEvent::Received(batch);
                let _ = self.sink.try_send(self.connection, event);
            }
        }
    }

    fn take(&self, data: &[u8], from: SocketAddr, batch: &mut Vec<PeerDatagram>) {
        if data.is_empty() || data.len() > MAX_PEER_DATAGRAM_BYTES {
            return;
        }
        self.guard
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .received(from, data);
        batch.push(PeerDatagram {
            socket: self.address,
            remote: from,
            data: data.to_vec(),
        });
    }
}

/// A closed port at another computer shows up as a reset, and a datagram beyond the buffer as an
/// error of its own. Neither says anything about this socket.
fn survives(kind: ErrorKind) -> bool {
    !matches!(
        kind,
        ErrorKind::NotConnected | ErrorKind::PermissionDenied | ErrorKind::InvalidInput
    )
}
