//! Browser messages for shared and service workers, and for the pages that use them.

use crate::renderer_protocol::{DocumentId, WorkerServiceUpdate};
use std::sync::mpsc;

/// A page can load every resource through a service worker, and each takes several messages.
pub(in crate::renderer_process::broker) const MAX_QUEUED_WORKER_SERVICE_UPDATES: usize = 4096;

#[derive(Clone)]
pub struct WorkerServiceSink {
    document: DocumentId,
    updates: mpsc::SyncSender<WorkerServiceUpdate>,
    wake: super::super::wake::BrokerWake,
}

impl WorkerServiceSink {
    pub(in crate::renderer_process::broker) fn new(
        document: DocumentId,
        updates: mpsc::SyncSender<WorkerServiceUpdate>,
        wake: super::super::wake::BrokerWake,
    ) -> Self {
        Self {
            document,
            updates,
            wake,
        }
    }

    /// Queues one message in order. A full queue refuses it: script decides how many there are,
    /// so the sender drops the message instead of ending the receiving process.
    pub fn try_send(&self, target: u32, payload: String) -> Result<(), String> {
        let update = WorkerServiceUpdate {
            document: self.document,
            target,
            payload,
        };
        update.validate().map_err(|error| error.to_string())?;
        self.updates
            .try_send(update)
            .map_err(|error| format!("worker service queue: {error}"))?;
        self.wake.notify();
        Ok(())
    }
}
