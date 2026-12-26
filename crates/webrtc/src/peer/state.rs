//! The states of a connection, and the picture of everything that a page's objects mirror.
//!
//! https://www.w3.org/TR/webrtc/#rtcpeerconnectionstate-enum

use super::*;
use crate::jsep::{Applied, Transceiver};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Gathering {
    New,
    Running,
    Complete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ice {
    New,
    Checking,
    Connected,
    Completed,
    Disconnected,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Dtls {
    New,
    Connecting,
    Connected,
    Closed,
    Failed,
}

#[derive(Debug, Default)]
pub(super) struct Traffic {
    pub bytes_sent: u64,
    pub bytes_received: u64,
    pub packets_sent: u64,
    pub packets_received: u64,
    pub frames_sent: u64,
    pub frames_received: u64,
    pub messages_sent: u64,
    pub messages_received: u64,
}

fn gathering_state(gathering: Gathering) -> &'static str {
    match gathering {
        Gathering::New => "new",
        Gathering::Running => "gathering",
        Gathering::Complete => "complete",
    }
}

impl Peer {
    fn connection_state(&self) -> &'static str {
        match (self.ice, self.dtls) {
            _ if self.closed => "closed",
            (Ice::Failed, _) | (_, Dtls::Failed) => "failed",
            (Ice::Disconnected, _) => "disconnected",
            (Ice::New, Dtls::New) => "new",
            (Ice::Connected | Ice::Completed, Dtls::Connected | Dtls::Closed) => "connected",
            _ => "connecting",
        }
    }

    fn ice_state(&self) -> &'static str {
        match self.ice {
            _ if self.closed => "closed",
            Ice::New => "new",
            Ice::Checking => "checking",
            Ice::Connected => "connected",
            Ice::Completed => "completed",
            Ice::Disconnected => "disconnected",
            Ice::Failed => "failed",
        }
    }

    fn dtls_state(&self) -> &'static str {
        match self.dtls {
            _ if self.closed => "closed",
            Dtls::New => "new",
            Dtls::Connecting => "connecting",
            Dtls::Connected => "connected",
            Dtls::Closed => "closed",
            Dtls::Failed => "failed",
        }
    }

    /// Everything that attributes show.
    pub fn snapshot(&self) -> Value {
        let negotiator = &self.negotiator;
        let local = |applied: &Option<Applied>| {
            applied.as_ref().map(
                |applied| json!({ "type": applied.kind.name(), "sdp": negotiator.local_text(applied) }),
            )
        };
        let remote = |applied: &Option<Applied>| {
            applied.as_ref().map(
                |applied| json!({ "type": applied.kind.name(), "sdp": self.remote_text(applied) }),
            )
        };
        json!({
            "signaling": if self.closed { "closed" } else { negotiator.signaling.name() },
            "ice": self.ice_state(),
            "dtls": self.dtls_state(),
            "connection": self.connection_state(),
            "gathering": gathering_state(self.gathering),
            "currentLocal": local(&negotiator.current_local),
            "pendingLocal": local(&negotiator.pending_local),
            "currentRemote": remote(&negotiator.current_remote),
            "pendingRemote": remote(&negotiator.pending_remote),
            "transceivers": negotiator.transceivers.iter().map(describe).collect::<Vec<_>>(),
            "sctp": negotiator.data.is_some() && negotiator.current_local.is_some(),
            "maxMessageSize": self.max_message_size(),
            "fingerprint": negotiator.fingerprint,
            "controlling": negotiator.controlling == Some(true),
            // Ports are enough to find the candidates, and tell no hidden address.
            "path": self.path.map(|(own, other)| [own.port(), other.port()]),
        })
    }

    pub fn statistics(&self) -> Value {
        let traffic = &self.traffic;
        json!({
            "bytesSent": traffic.bytes_sent,
            "bytesReceived": traffic.bytes_received,
            "packetsSent": traffic.packets_sent,
            "packetsReceived": traffic.packets_received,
            "framesSent": traffic.frames_sent,
            "framesReceived": traffic.frames_received,
            "messagesSent": traffic.messages_sent,
            "messagesReceived": traffic.messages_received,
        })
    }
}

fn describe(transceiver: &Transceiver) -> Value {
    json!({
        "id": transceiver.id,
        "kind": transceiver.kind.name(),
        "mid": transceiver.mid,
        "direction": transceiver.direction.to_string(),
        "current": transceiver.current.map(|direction| direction.to_string()),
        "stopping": transceiver.stopping,
        "receiving": transceiver.remote.receiving,
        "remoteTrack": transceiver.remote.track,
        "remoteStreams": transceiver.remote.streams,
        "codecs": transceiver.codecs.iter().map(describe_codec).collect::<Vec<_>>(),
        "extensions": transceiver.extensions,
        "peerParameters": transceiver.peer_parameters,
    })
}

/// A codec with the names that script uses.
pub fn describe_codec(codec: &sdp::Codec) -> Value {
    let mut parts = codec.name.split('/');
    let name = parts.next().unwrap_or_default();
    let clock: u32 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    let channels: Option<u32> = parts.next().and_then(|part| part.parse().ok());
    json!({
        "payloadType": codec.payload,
        "name": name,
        "clockRate": clock,
        "channels": channels,
        "sdpFmtpLine": codec.parameters,
    })
}
