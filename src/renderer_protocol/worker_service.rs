//! The channel that carries shared and service workers across process boundaries.
//!
//! The browser owns these workers' lifetimes. Their threads run in a hidden renderer process of
//! their own, so a worker outlives the page that started it. Pages, workers and the browser
//! exchange JSON messages whose types live with the code that acts on them; this layer only
//! bounds and routes them.

use super::{DocumentId, ProtocolError};
use crate::fetch::RequestClient;

pub const MAX_WORKER_SERVICE_PAYLOAD_BYTES: usize = crate::limits::MAX_FRAME_PAYLOAD - 1024;
/// Set in the target or source of a message for a worker thread in the hidden process. The other
/// bits are the browser's number for that worker. Document channels never have it.
pub const WORKER_THREAD_TARGET: u32 = 1 << 31;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkerServiceRequest {
    pub document: DocumentId,
    /// The document channel or worker thread that sent the message.
    pub source: u32,
    pub client: RequestClient,
    pub payload: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkerServiceUpdate {
    pub document: DocumentId,
    pub target: u32,
    pub payload: String,
}

fn validate(route: u32, payload: &str) -> Result<(), ProtocolError> {
    if route == 0 || payload.is_empty() || payload.len() > MAX_WORKER_SERVICE_PAYLOAD_BYTES {
        return Err(ProtocolError::InvalidPayload("worker service message"));
    }
    Ok(())
}

impl WorkerServiceRequest {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        validate(self.source, &self.payload)
    }
}

impl WorkerServiceUpdate {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        validate(self.target, &self.payload)
    }
}
