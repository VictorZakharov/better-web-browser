//! The STUN messages that ask a server for an address. ICE's own checks are str0m's.
//!
//! https://www.rfc-editor.org/rfc/rfc8489

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use str0m::crypto::Sha1HmacProvider;

const COOKIE: u32 = 0x2112_a442;

pub(super) const BINDING: u16 = 0x001;
pub(super) const ALLOCATE: u16 = 0x003;
pub(super) const REFRESH: u16 = 0x004;
pub(super) const SEND: u16 = 0x006;
pub(super) const DATA_INDICATION: u16 = 0x007;
pub(super) const CREATE_PERMISSION: u16 = 0x008;

const USERNAME: u16 = 0x0006;
const MESSAGE_INTEGRITY: u16 = 0x0008;
const ERROR_CODE: u16 = 0x0009;
const LIFETIME: u16 = 0x000d;
const XOR_PEER_ADDRESS: u16 = 0x0012;
const DATA: u16 = 0x0013;
const REALM: u16 = 0x0014;
const NONCE: u16 = 0x0015;
const XOR_RELAYED_ADDRESS: u16 = 0x0016;
const REQUESTED_TRANSPORT: u16 = 0x0019;
const XOR_MAPPED_ADDRESS: u16 = 0x0020;

pub(super) type Transaction = [u8; 12];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Class {
    Request,
    Indication,
    Success,
    Failure,
}

pub(super) struct Writer {
    bytes: Vec<u8>,
    transaction: Transaction,
}

impl Writer {
    pub(super) fn new(method: u16, class: Class, transaction: Transaction) -> Self {
        let class = match class {
            Class::Request => 0,
            Class::Indication => 1,
            Class::Success => 2,
            Class::Failure => 3,
        };
        // The two class bits sit between the method's bits.
        let kind = (method & 0xf)
            | (method & 0x70) << 1
            | (method & 0xf80) << 2
            | (class & 1) << 4
            | (class & 2) << 7;
        let mut bytes = Vec::with_capacity(128);
        bytes.extend(kind.to_be_bytes());
        bytes.extend([0, 0]);
        bytes.extend(COOKIE.to_be_bytes());
        bytes.extend(transaction);
        Self { bytes, transaction }
    }

    fn attribute(&mut self, kind: u16, value: &[u8]) {
        let length = u16::try_from(value.len()).expect("attributes are datagram parts");
        self.bytes.extend(kind.to_be_bytes());
        self.bytes.extend(length.to_be_bytes());
        self.bytes.extend(value);
        while !self.bytes.len().is_multiple_of(4) {
            self.bytes.push(0);
        }
        self.set_length(self.bytes.len());
    }

    fn set_length(&mut self, total: usize) {
        let length = u16::try_from(total - 20).expect("a message is a datagram");
        self.bytes[2..4].copy_from_slice(&length.to_be_bytes());
    }

    pub(super) fn udp_transport(mut self) -> Self {
        self.attribute(REQUESTED_TRANSPORT, &[17, 0, 0, 0]);
        self
    }

    pub(super) fn lifetime(mut self, seconds: u32) -> Self {
        self.attribute(LIFETIME, &seconds.to_be_bytes());
        self
    }

    pub(super) fn peer(mut self, address: SocketAddr) -> Self {
        let value = xor_address(address, &self.transaction);
        self.attribute(XOR_PEER_ADDRESS, &value);
        self
    }

    pub(super) fn data(mut self, data: &[u8]) -> Self {
        self.attribute(DATA, data);
        self
    }

    #[cfg(test)]
    pub(super) fn addresses(mut self, mapped: SocketAddr, relayed: Option<SocketAddr>) -> Self {
        let value = xor_address(mapped, &self.transaction);
        self.attribute(XOR_MAPPED_ADDRESS, &value);
        if let Some(relayed) = relayed {
            let value = xor_address(relayed, &self.transaction);
            self.attribute(XOR_RELAYED_ADDRESS, &value);
        }
        self
    }

    #[cfg(test)]
    pub(super) fn challenge(mut self, code: u16, realm: &str, nonce: &str) -> Self {
        let value = [0, 0, (code / 100) as u8, (code % 100) as u8];
        self.attribute(ERROR_CODE, &value);
        self.attribute(REALM, realm.as_bytes());
        self.attribute(NONCE, nonce.as_bytes());
        self
    }

    pub(super) fn finish(self) -> Vec<u8> {
        self.bytes
    }

    pub(super) fn signed(
        mut self,
        user: &str,
        realm: &str,
        nonce: &str,
        key: &[u8],
        hmac: &dyn Sha1HmacProvider,
    ) -> Vec<u8> {
        self.attribute(USERNAME, user.as_bytes());
        self.attribute(REALM, realm.as_bytes());
        self.attribute(NONCE, nonce.as_bytes());
        // The length already counts the signature while that is computed.
        self.set_length(self.bytes.len() + 24);
        let signature = hmac.sha1_hmac(key, &[&self.bytes]);
        self.attribute(MESSAGE_INTEGRITY, &signature);
        self.bytes
    }
}

#[derive(Debug)]
pub(super) struct Message<'a> {
    pub method: u16,
    pub class: Class,
    pub transaction: Transaction,
    pub error: Option<u16>,
    pub realm: Option<&'a str>,
    pub nonce: Option<&'a str>,
    pub lifetime: Option<u32>,
    pub mapped: Option<SocketAddr>,
    pub relayed: Option<SocketAddr>,
    pub peer: Option<SocketAddr>,
    pub data: Option<&'a [u8]>,
}

impl<'a> Message<'a> {
    pub(super) fn parse(bytes: &'a [u8]) -> Option<Self> {
        let (kind, transaction) = header(bytes)?;
        let mut message = Self {
            method: (kind & 0xf) | (kind >> 1) & 0x70 | (kind >> 2) & 0xf80,
            class: class(kind),
            transaction,
            error: None,
            realm: None,
            nonce: None,
            lifetime: None,
            mapped: None,
            relayed: None,
            peer: None,
            data: None,
        };
        let mut rest = &bytes[20..];
        while let Some((head, tail)) = rest.split_first_chunk::<4>() {
            let kind = u16::from_be_bytes([head[0], head[1]]);
            let length = usize::from(u16::from_be_bytes([head[2], head[3]]));
            let value = tail.get(..length)?;
            rest = tail.get(length.next_multiple_of(4)..)?;
            message.attribute(kind, value)?;
        }
        Some(message)
    }

    fn attribute(&mut self, kind: u16, value: &'a [u8]) -> Option<()> {
        let address = || read_address(value, &self.transaction);
        match kind {
            ERROR_CODE => {
                let code = value.get(2..4)?;
                self.error = Some(u16::from(code[0] & 7) * 100 + u16::from(code[1]));
            }
            REALM => self.realm = std::str::from_utf8(value).ok(),
            NONCE => self.nonce = std::str::from_utf8(value).ok(),
            LIFETIME => self.lifetime = Some(u32::from_be_bytes(value.try_into().ok()?)),
            XOR_MAPPED_ADDRESS => self.mapped = address(),
            XOR_RELAYED_ADDRESS => self.relayed = address(),
            XOR_PEER_ADDRESS => self.peer = address(),
            DATA => self.data = Some(value),
            _ => {}
        }
        Some(())
    }
}

/// The message type and transaction, when the header is that of STUN and fits the length.
fn header(bytes: &[u8]) -> Option<(u16, Transaction)> {
    let header = bytes.first_chunk::<20>()?;
    let kind = u16::from_be_bytes([header[0], header[1]]);
    let length = usize::from(u16::from_be_bytes([header[2], header[3]]));
    if kind & 0xc000 != 0
        || header[4..8] != COOKIE.to_be_bytes()
        || length != bytes.len() - 20
        || !length.is_multiple_of(4)
    {
        return None;
    }
    Some((kind, header[8..].try_into().ok()?))
}

fn class(kind: u16) -> Class {
    match (kind >> 4) & 1 | (kind >> 7) & 2 {
        0 => Class::Request,
        1 => Class::Indication,
        2 => Class::Success,
        _ => Class::Failure,
    }
}

fn mask(transaction: &Transaction) -> [u8; 16] {
    let mut mask = [0; 16];
    mask[..4].copy_from_slice(&COOKIE.to_be_bytes());
    mask[4..].copy_from_slice(transaction);
    mask
}

fn xor_address(address: SocketAddr, transaction: &Transaction) -> Vec<u8> {
    let port = address.port() ^ (COOKIE >> 16) as u16;
    let (family, ip) = match address.ip() {
        IpAddr::V4(ip) => (1, ip.octets().to_vec()),
        IpAddr::V6(ip) => (2, ip.octets().to_vec()),
    };
    let mut value = vec![0, family];
    value.extend(port.to_be_bytes());
    value.extend(
        ip.iter()
            .zip(mask(transaction))
            .map(|(byte, mask)| byte ^ mask),
    );
    value
}

fn read_address(value: &[u8], transaction: &Transaction) -> Option<SocketAddr> {
    let port = u16::from_be_bytes([*value.get(2)?, *value.get(3)?]) ^ (COOKIE >> 16) as u16;
    let mut ip = value.get(4..)?.to_vec();
    for (byte, mask) in ip.iter_mut().zip(mask(transaction)) {
        *byte ^= mask;
    }
    let ip = match value[1] {
        1 => IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(ip).ok()?)),
        2 => IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(ip).ok()?)),
        _ => return None,
    };
    Some(SocketAddr::new(ip, port))
}
