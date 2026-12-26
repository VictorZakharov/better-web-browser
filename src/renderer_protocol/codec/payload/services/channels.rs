//! Traffic of long-lived channels: storage, databases, sockets, broadcasts and workers.

use super::super::{
    broadcast_channel, database, peer_sockets, storage_sync, websocket, worker_service,
};
use super::frame;
use crate::renderer_protocol::{BrowserMessage, ProtocolError, RendererMessage};

pub(in super::super) fn encode_browser(
    message: &BrowserMessage,
) -> Result<(u16, Vec<u8>), ProtocolError> {
    match message {
        BrowserMessage::StorageSync(sync) => frame(0x0138, storage_sync::encode(sync)),
        BrowserMessage::WebSocketEvent(event) => frame(0x0171, websocket::encode_event(event)),
        BrowserMessage::DatabaseEvent(event) => frame(0x0181, database::encode_event(event)),
        BrowserMessage::BroadcastDelivery(delivery) => {
            frame(0x0201, broadcast_channel::encode_delivery(delivery))
        }
        BrowserMessage::WorkerServiceUpdate(update) => {
            frame(0x0271, worker_service::encode_update(update))
        }
        BrowserMessage::PeerSocketUpdate(update) => {
            frame(0x0281, peer_sockets::encode_update(update))
        }
        _ => Err(ProtocolError::InvalidPayload("browser service message")),
    }
}

pub(in super::super) fn decode_browser(
    kind: u16,
    payload: &[u8],
) -> Result<BrowserMessage, ProtocolError> {
    match kind {
        0x0138 => storage_sync::decode(payload).map(BrowserMessage::StorageSync),
        0x0171 => websocket::decode_event(payload).map(BrowserMessage::WebSocketEvent),
        0x0181 => database::decode_event(payload).map(BrowserMessage::DatabaseEvent),
        0x0201 => {
            broadcast_channel::decode_delivery(payload).map(BrowserMessage::BroadcastDelivery)
        }
        0x0271 => worker_service::decode_update(payload).map(BrowserMessage::WorkerServiceUpdate),
        0x0281 => peer_sockets::decode_update(payload).map(BrowserMessage::PeerSocketUpdate),
        _ => Err(ProtocolError::UnexpectedMessage(kind)),
    }
}

pub(in super::super) fn encode_renderer(
    message: &RendererMessage,
) -> Result<(u16, Vec<u8>), ProtocolError> {
    match message {
        RendererMessage::WebSocketCommand(command) => {
            frame(0x0170, websocket::encode_command(command))
        }
        RendererMessage::DatabaseCommand(command) => {
            frame(0x0180, database::encode_command(command))
        }
        RendererMessage::BroadcastCommand(command) => {
            frame(0x0200, broadcast_channel::encode_command(command))
        }
        RendererMessage::WorkerServiceRequest(request) => {
            frame(0x0270, worker_service::encode_request(request))
        }
        RendererMessage::PeerSocketCommand(command) => {
            frame(0x0280, peer_sockets::encode_command(command))
        }
        _ => Err(ProtocolError::InvalidPayload("renderer service message")),
    }
}

pub(in super::super) fn decode_renderer(
    kind: u16,
    payload: &[u8],
) -> Result<RendererMessage, ProtocolError> {
    match kind {
        0x0170 => websocket::decode_command(payload).map(RendererMessage::WebSocketCommand),
        0x0180 => database::decode_command(payload).map(RendererMessage::DatabaseCommand),
        0x0200 => broadcast_channel::decode_command(payload).map(RendererMessage::BroadcastCommand),
        0x0270 => {
            worker_service::decode_request(payload).map(RendererMessage::WorkerServiceRequest)
        }
        0x0280 => peer_sockets::decode_command(payload).map(RendererMessage::PeerSocketCommand),
        _ => Err(ProtocolError::UnexpectedMessage(kind)),
    }
}
