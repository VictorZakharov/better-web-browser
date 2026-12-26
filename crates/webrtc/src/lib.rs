//! WebRTC without any I/O of its own. [`Peer`] negotiates with session descriptions, gathers
//! candidates from STUN and TURN servers, and runs ICE, DTLS, SCTP data channels and SRTP. Its
//! owner moves datagrams, resolves names and keeps time.
//!
//! str0m supplies the protocols once a connection is negotiated. The negotiation itself lives
//! here, because pages need all of JSEP: transceivers, rollback, stopping and trickled
//! candidates.
//!
//! https://www.w3.org/TR/webrtc/
//! https://www.rfc-editor.org/rfc/rfc8829

mod certificate;
mod channels;
mod codecs;
mod engine;
mod error;
mod gather;
mod jsep;
mod peer;
pub mod sdp;
#[cfg(test)]
mod tests;

pub use certificate::Certificate;
pub use channels::{ChannelOptions, ChannelState};
pub use codecs::capabilities;
pub use error::{Error, ErrorKind};
pub use gather::{IceServer, parse_server_url};
pub use jsep::{Kind as DescriptionKind, TransceiverOptions};
pub use peer::{Configuration, Event, MediaFrame, Output, Peer, Request, describe_codec};

/// `length` characters that ICE allows and nobody can guess.
fn random_text(length: usize) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    random_bytes(length)
        .into_iter()
        .map(|byte| char::from(LETTERS[usize::from(byte & 63)]))
        .collect()
}

fn random_bytes(length: usize) -> Vec<u8> {
    let mut bytes = vec![0; length];
    getrandom::fill(&mut bytes).expect("the system supplies random numbers");
    bytes
}
