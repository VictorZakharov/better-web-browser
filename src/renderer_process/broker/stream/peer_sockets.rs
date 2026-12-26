//! What peer-to-peer connections receive from the network.

use crate::renderer_protocol::{DocumentId, PeerSocketEvent, PeerSocketUpdate};
use std::sync::mpsc;

pub(in crate::renderer_process::broker) const MAX_QUEUED_PEER_SOCKET_UPDATES: usize = 1024;

#[derive(Clone)]
pub struct PeerSocketSink {
    document: DocumentId,
    updates: mpsc::SyncSender<PeerSocketUpdate>,
    wake: super::super::wake::BrokerWake,
}

impl PeerSocketSink {
    pub(in crate::renderer_process::broker) fn new(
        document: DocumentId,
        updates: mpsc::SyncSender<PeerSocketUpdate>,
        wake: super::super::wake::BrokerWake,
    ) -> Self {
        Self {
            document,
            updates,
            wake,
        }
    }

    /// Never waits. Datagrams that a busy page has no room for are lost, as in the network.
    pub fn try_send(&self, connection: u32, event: PeerSocketEvent) -> Result<(), String> {
        let update = PeerSocketUpdate {
            document: self.document,
            connection,
            event,
        };
        update.validate().map_err(|error| error.to_string())?;
        self.updates
            .try_send(update)
            .map_err(|error| format!("peer socket queue: {error}"))?;
        self.wake.notify();
        Ok(())
    }
}
