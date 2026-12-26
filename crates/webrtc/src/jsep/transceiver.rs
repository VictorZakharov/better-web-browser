//! One pair of a sender and a receiver, which share a section of the descriptions.

use super::*;

#[derive(Clone, Debug)]
pub(crate) struct Transceiver {
    pub id: u32,
    pub kind: sdp::Kind,
    pub mid: Option<String>,
    /// What the page wants, and what both sides last agreed on.
    pub direction: Direction,
    pub current: Option<Direction>,
    pub stopping: bool,
    pub stopped: bool,
    /// Made by `addTrack`, so an offered section may use it.
    pub by_add_track: bool,
    /// Made by a remote offer that a rollback takes back.
    pub by_remote: bool,
    /// The identifiers that `a=msid` announces for the sender.
    pub track: String,
    pub streams: Vec<String>,
    pub remote: Remote,
    pub codecs: Vec<Codec>,
    pub extensions: Vec<(u8, String)>,
    /// What the other side takes of the first codec.
    pub peer_parameters: String,
    pub preferences: Option<Vec<Codec>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Remote {
    pub receiving: bool,
    pub track: String,
    pub streams: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct TransceiverOptions {
    pub kind: sdp::Kind,
    pub direction: Direction,
    pub track: String,
    pub streams: Vec<String>,
    pub by_add_track: bool,
}

impl Negotiator {
    pub(crate) fn add_transceiver(&mut self, options: TransceiverOptions) -> u32 {
        let id = self.next_transceiver;
        self.next_transceiver += 1;
        self.transceivers.push(Transceiver {
            id,
            kind: options.kind,
            mid: None,
            direction: options.direction,
            current: None,
            stopping: false,
            stopped: false,
            by_add_track: options.by_add_track,
            by_remote: false,
            track: options.track,
            streams: options.streams,
            remote: Remote::default(),
            codecs: Vec::new(),
            extensions: Vec::new(),
            peer_parameters: String::new(),
            preferences: None,
        });
        id
    }

    /// The transceiver goes away with the next negotiation.
    pub(crate) fn stop(&mut self, id: u32) -> Result<()> {
        let transceiver = self.transceiver(id)?;
        transceiver.stopping = true;
        transceiver.direction = Direction::Inactive;
        Ok(())
    }

    /// Whether `addTrack` may send on this transceiver instead of adding one.
    /// https://www.w3.org/TR/webrtc/#dom-rtcpeerconnection-addtrack
    pub(crate) fn reusable(&self, kind: &sdp::Kind, used: &[u32]) -> Option<u32> {
        self.transceivers
            .iter()
            .find(|transceiver| {
                transceiver.kind == *kind
                    && !transceiver.stopping
                    && !transceiver.stopped
                    && !used.contains(&transceiver.id)
            })
            .map(|transceiver| transceiver.id)
    }
}
