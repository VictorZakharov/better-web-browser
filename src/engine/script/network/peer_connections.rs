//! `RTCPeerConnection` for script. Each connection runs here, next to the page, and only its
//! datagrams go through the browser. A call answers with everything that it changed, so script
//! never sees half a change.
//!
//! https://www.w3.org/TR/webrtc/

mod calls;
mod events;
mod media;

pub(crate) use media::{PeerVideoJob, PeerVideoOutcome, PeerVideoResult, PeerVideoWork};

use super::super::binding_helpers::{argument_id, argument_string, js_string};
use super::super::engine::{JsNativeError, JsResult, JsValue};
use super::super::host_state::HostState;
use crate::fetch::RequestClient;
use crate::renderer_protocol::{
    DocumentId, MAX_PEER_DATAGRAM_BYTES, MAX_PEER_DATAGRAMS, MediaCaptureFrame, PeerDatagram,
    PeerSocketEvent, PeerSocketOperation,
};
use breeze_webrtc::{Certificate, Output, Peer, Request};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Instant;

/// As many connections as one page can use at once.
const MAX_PEERS: usize = 64;
const MAX_CERTIFICATES: usize = 64;

#[derive(Debug)]
pub(crate) struct PeerSocketAction {
    pub connection: u32,
    pub client: RequestClient,
    pub operation: PeerSocketOperation,
}

#[derive(Default)]
pub(in crate::engine::script) struct PeerConnections {
    peers: HashMap<u32, Peer>,
    certificates: Vec<Certificate>,
    outgoing: Vec<PeerSocketAction>,
    media: media::Media,
}

/// What a call or an event reports to script.
struct Report {
    text: Value,
    /// Messages of data channels, which the text refers to by number.
    bytes: Vec<Vec<u8>>,
}

impl PeerConnections {
    pub(in crate::engine::script) fn has_outgoing(&self) -> bool {
        !self.outgoing.is_empty()
    }

    pub(in crate::engine::script) fn take_outgoing(&mut self) -> Vec<PeerSocketAction> {
        std::mem::take(&mut self.outgoing)
    }

    /// Sends what a frame that is gone left to send.
    pub(in crate::engine::script) fn adopt(&mut self, outgoing: Vec<PeerSocketAction>) {
        self.outgoing.extend(outgoing);
    }

    /// Ends every connection because its document goes away.
    pub(in crate::engine::script) fn close_all(&mut self, client: RequestClient) {
        for (connection, mut peer) in std::mem::take(&mut self.peers) {
            self.media.close(connection);
            peer.close(Instant::now());
            let output = peer.take_output();
            self.send(connection, client, output.datagrams);
            self.outgoing.push(PeerSocketAction {
                connection,
                client,
                operation: PeerSocketOperation::Close,
            });
        }
        self.certificates.clear();
    }

    fn send(
        &mut self,
        connection: u32,
        client: RequestClient,
        datagrams: Vec<(std::net::SocketAddr, std::net::SocketAddr, Vec<u8>)>,
    ) {
        let mut datagrams = datagrams
            .into_iter()
            .filter(|(_, _, data)| !data.is_empty() && data.len() <= MAX_PEER_DATAGRAM_BYTES)
            .map(|(socket, remote, data)| PeerDatagram {
                socket,
                remote,
                data,
            })
            .peekable();
        while datagrams.peek().is_some() {
            let operation =
                PeerSocketOperation::Send(datagrams.by_ref().take(MAX_PEER_DATAGRAMS).collect());
            self.outgoing.push(PeerSocketAction {
                connection,
                client,
                operation,
            });
        }
    }

    /// Passes on what the connection wants from the network, and tells script the rest.
    fn collect(&mut self, connection: u32, client: RequestClient) -> Report {
        let Some(peer) = self.peers.get_mut(&connection) else {
            return Report {
                text: json!({}),
                bytes: Vec::new(),
            };
        };
        let Output {
            datagrams,
            requests,
            events,
            next,
        } = peer.take_output();
        let mut report = events::report(peer, &mut self.media, connection, events);
        let delay = next.map(|next| next.saturating_duration_since(Instant::now()));
        report.text["next"] = json!(delay.map(|delay| delay.as_secs_f64() * 1_000.0));
        if report.text["changed"] == true {
            report.text["snapshot"] = peer.snapshot();
        }
        for request in requests {
            let operation = match request {
                Request::OpenSockets => PeerSocketOperation::Open,
                Request::Resolve { id, host } => PeerSocketOperation::Resolve { request: id, host },
            };
            self.outgoing.push(PeerSocketAction {
                connection,
                client,
                operation,
            });
        }
        self.send(connection, client, datagrams);
        report
    }

    /// Whether a picture is with the media process.
    pub(in crate::engine::script) fn waits_for_video(&self) -> bool {
        self.media.is_waiting()
    }

    pub(in crate::engine::script) fn take_video_jobs(&mut self) -> Vec<PeerVideoJob> {
        self.media.take_jobs()
    }

    /// Received sound and pictures that script and its elements should get now.
    pub(in crate::engine::script) fn take_frames(
        &mut self,
        document: DocumentId,
    ) -> Vec<MediaCaptureFrame> {
        self.media.take_frames(document)
    }

    /// Sends a captured or received frame on. Each report is for the connection before it.
    pub(in crate::engine::script) fn offer(
        &mut self,
        client: RequestClient,
        frame: &MediaCaptureFrame,
    ) -> Vec<(u32, JsValue)> {
        let sent = self.media.offer(Instant::now(), &mut self.peers, frame);
        sent.into_iter()
            .map(|connection| (connection, self.collect(connection, client).into_value()))
            .collect()
    }

    pub(in crate::engine::script) fn finish_video(
        &mut self,
        client: RequestClient,
        result: PeerVideoResult,
    ) -> Option<(u32, JsValue)> {
        let (connection, _) = result.end;
        let peer = self.peers.get_mut(&connection);
        self.media
            .finish(Instant::now(), peer, result)
            .then(|| (connection, self.collect(connection, client).into_value()))
    }

    /// Something from the network for a connection. Script learns what came of it.
    pub(in crate::engine::script) fn deliver(
        &mut self,
        connection: u32,
        client: RequestClient,
        event: PeerSocketEvent,
    ) -> Option<JsValue> {
        let peer = self.peers.get_mut(&connection)?;
        let now = Instant::now();
        match event {
            PeerSocketEvent::Opened(sockets) => peer.sockets_opened(
                now,
                sockets
                    .into_iter()
                    .map(|socket| (socket.address, socket.name))
                    .collect(),
            ),
            PeerSocketEvent::Resolved { request, addresses } => {
                peer.resolved(now, request, &addresses);
            }
            PeerSocketEvent::Received(datagrams) => {
                for datagram in datagrams {
                    peer.receive(now, datagram.socket, datagram.remote, &datagram.data);
                }
            }
        }
        Some(self.collect(connection, client).into_value())
    }
}

impl Report {
    fn into_value(self) -> JsValue {
        let mut values = vec![js_string(self.text.to_string())];
        values.extend(self.bytes.into_iter().map(JsValue::Bytes));
        JsValue::Array(values)
    }
}

fn create(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    if state.peer_connections.peers.len() >= MAX_PEERS {
        return Err(JsNativeError::range()
            .with_message("Too many peer connections")
            .into());
    }
    let id = state
        .fetch_identifiers
        .borrow_mut()
        .allocate(state.document.id())?;
    let created = state
        .peer_connections
        .create(id, &argument_string(args, 1)?);
    Ok(js_string(created.to_string()))
}

fn add_certificate(state: &mut HostState) -> JsResult<JsValue> {
    let certificate = state
        .peer_connections
        .add_certificate()
        .ok_or_else(|| JsNativeError::range().with_message("Too many certificates"))?;
    Ok(js_string(certificate.to_string()))
}

fn add_receiver(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    // The number under which the frames of this receiver's track arrive.
    let id = state
        .fetch_identifiers
        .borrow_mut()
        .allocate(state.document.id())?;
    let end = (argument_id(args, 1), argument_id(args, 2));
    state.peer_connections.media.add_receiver(end, id);
    Ok(JsValue::from(id))
}

fn send_track(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let end = (argument_id(args, 1), argument_id(args, 2));
    let source = argument_id(args, 3).into();
    state
        .peer_connections
        .media
        .send_track(end, source, &argument_string(args, 4)?);
    Ok(JsValue::undefined())
}

fn call(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let name = argument_string(args, 2)?;
    let input = argument_string(args, 3)?;
    let report =
        state
            .peer_connections
            .call(argument_id(args, 1), state.fetch_client, &name, &input);
    Ok(report.into_value())
}

fn send(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let connection = argument_id(args, 1);
    let channel = argument_id(args, 2);
    let (binary, data) = match args.get(3).and_then(JsValue::as_bytes) {
        Some(bytes) => (true, bytes.to_vec()),
        None => (false, argument_string(args, 3)?.into_bytes()),
    };
    let report =
        state
            .peer_connections
            .send_message(connection, state.fetch_client, channel, binary, data);
    Ok(report.into_value())
}

pub(in crate::engine::script) fn dispatch(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let answer = match operation {
        "peerCapabilities" => {
            argument_string(args, 1).map(|kind| js_string(calls::capabilities(&kind).to_string()))
        }
        "peerCertificate" => add_certificate(state),
        "peerCreate" => create(args, state),
        "peerReceiver" => add_receiver(args, state),
        "peerSendTrack" => send_track(args, state),
        "peerCall" => call(args, state),
        "peerSend" => send(args, state),
        _ => return Ok(None),
    };
    answer.map(Some)
}
