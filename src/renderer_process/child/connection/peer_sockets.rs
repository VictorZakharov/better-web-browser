//! Traffic of peer-to-peer connections.

use super::*;
use crate::renderer_protocol::{PeerSocketCommand, PeerSocketUpdate};

impl ChildConnection {
    pub(in crate::renderer_process::child) fn send_peer_socket_command(
        &mut self,
        command: PeerSocketCommand,
    ) -> Result<(), String> {
        command.validate().map_err(|error| error.to_string())?;
        self.writer
            .send_renderer(&RendererMessage::PeerSocketCommand(command))
            .map_err(|error| error.to_string())
    }

    pub(super) fn deliver_peer_socket_update(
        &mut self,
        update: PeerSocketUpdate,
    ) -> Result<(), String> {
        update.validate().map_err(|error| error.to_string())?;
        self.deliver_to_document(update.document, |runtime, connection| {
            runtime.deliver_peer_socket_update(update, connection)
        })
    }
}
