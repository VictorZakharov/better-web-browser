//! UDP for peer-to-peer connections. The connection itself lives in the renderer, which has no
//! network; the browser opens the sockets and decides which datagrams may leave.

use super::{DocumentId, ProtocolError};
use crate::fetch::RequestClient;
use std::net::{IpAddr, SocketAddr};

/// More than any path carries in one piece.
pub const MAX_PEER_DATAGRAM_BYTES: usize = 2048;
pub const MAX_PEER_DATAGRAMS: usize = 512;
const MAX_HOST_BYTES: usize = 253;
const MAX_ADDRESSES: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerDatagram {
    /// The local socket.
    pub socket: SocketAddr,
    pub remote: SocketAddr,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PeerSocketOperation {
    /// One socket for each address of this computer that reaches other computers.
    Open,
    Resolve {
        request: u32,
        host: String,
    },
    Send(Vec<PeerDatagram>),
    Close,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerSocketCommand {
    pub document: DocumentId,
    pub connection: u32,
    pub client: RequestClient,
    pub operation: PeerSocketOperation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerSocket {
    pub address: SocketAddr,
    /// What pages see instead of the address, unless the user trusts them with more.
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PeerSocketEvent {
    Opened(Vec<PeerSocket>),
    Resolved {
        request: u32,
        addresses: Vec<IpAddr>,
    },
    Received(Vec<PeerDatagram>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerSocketUpdate {
    pub document: DocumentId,
    pub connection: u32,
    pub event: PeerSocketEvent,
}

fn check(valid: bool, what: &'static str) -> Result<(), ProtocolError> {
    valid
        .then_some(())
        .ok_or(ProtocolError::InvalidPayload(what))
}

fn check_datagrams(datagrams: &[PeerDatagram]) -> Result<(), ProtocolError> {
    let fits = |datagram: &PeerDatagram| {
        !datagram.data.is_empty() && datagram.data.len() <= MAX_PEER_DATAGRAM_BYTES
    };
    check(
        !datagrams.is_empty()
            && datagrams.len() <= MAX_PEER_DATAGRAMS
            && datagrams.iter().all(fits),
        "peer datagrams",
    )
}

impl PeerSocketCommand {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        check(self.connection != 0, "peer connection identifier")?;
        match &self.operation {
            PeerSocketOperation::Open | PeerSocketOperation::Close => Ok(()),
            PeerSocketOperation::Resolve { host, .. } => check(
                !host.is_empty() && host.len() <= MAX_HOST_BYTES,
                "peer host name",
            ),
            PeerSocketOperation::Send(datagrams) => check_datagrams(datagrams),
        }
    }
}

impl PeerSocketUpdate {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        check(self.connection != 0, "peer connection identifier")?;
        match &self.event {
            PeerSocketEvent::Opened(sockets) => check(
                sockets.len() <= MAX_ADDRESSES
                    && sockets.iter().all(|socket| {
                        socket
                            .name
                            .as_ref()
                            .is_none_or(|name| !name.is_empty() && name.len() <= MAX_HOST_BYTES)
                    }),
                "peer sockets",
            ),
            PeerSocketEvent::Resolved { addresses, .. } => {
                check(addresses.len() <= MAX_ADDRESSES, "peer addresses")
            }
            PeerSocketEvent::Received(datagrams) => check_datagrams(datagrams),
        }
    }
}
