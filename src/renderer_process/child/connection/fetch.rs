//! Renderer-side bounded Fetch request transfer and interleaved response assembly.

pub(in crate::renderer_process::child) mod state;

use super::*;
use crate::limits::{
    MAX_DEFERRED_RENDERER_MESSAGES, MAX_DEFERRED_RENDERER_STATE_MESSAGES,
    MAX_RENDERER_FETCH_REQUESTS_PER_BATCH,
};
use crate::renderer_protocol::{BrowserFetchResponse, DocumentInput, RendererFetchRequest};
use std::collections::HashSet;

pub(in crate::renderer_process::child) struct PendingFetchBatch {
    document: DocumentId,
    batch_id: u64,
    expected: HashSet<u64>,
}

impl PendingFetchBatch {
    pub(in crate::renderer_process::child) fn is_empty(&self) -> bool {
        self.expected.is_empty()
    }

    pub(in crate::renderer_process::child) fn split(
        self,
        first: HashSet<u64>,
    ) -> Result<(Option<Self>, Option<Self>), String> {
        if !first.is_subset(&self.expected) {
            return Err("Fetch batch split contains an unknown request".into());
        }
        let second = self.expected.difference(&first).copied().collect();
        let make = |expected: HashSet<u64>| {
            (!expected.is_empty()).then_some(Self {
                document: self.document,
                batch_id: self.batch_id,
                expected,
            })
        };
        Ok((make(first), make(second)))
    }
}

impl ChildConnection {
    pub(in crate::renderer_process::child) fn start_streaming_fetch_batch(
        &mut self,
        document: DocumentId,
        requests: Vec<RendererFetchRequest>,
    ) -> Result<Option<PendingFetchBatch>, String> {
        self.start_fetch_batch_with_mode(document, requests, true)
    }

    pub(in crate::renderer_process::child) fn start_fetch_batch(
        &mut self,
        document: DocumentId,
        requests: Vec<RendererFetchRequest>,
    ) -> Result<Option<PendingFetchBatch>, String> {
        self.start_fetch_batch_with_mode(document, requests, false)
    }

    fn start_fetch_batch_with_mode(
        &mut self,
        document: DocumentId,
        requests: Vec<RendererFetchRequest>,
        stream_script_api: bool,
    ) -> Result<Option<PendingFetchBatch>, String> {
        if requests.is_empty() {
            return Ok(None);
        }
        let mut expected = validate_batch(document, &requests)?;
        let batch_id = self.next_batch_id;
        self.next_batch_id = batch_id.checked_add(1).unwrap_or(1);
        let streaming = requests
            .iter()
            .filter(|request| {
                request.head.initiator != crate::renderer_protocol::FetchInitiator::Beacon
            })
            .map(|request| {
                (
                    request.head.request_id,
                    stream_script_api && request.head.initiator.streams_response(),
                )
            })
            .collect::<Vec<_>>();
        expected.retain(|id| streaming.iter().any(|(registered, _)| id == registered));
        self.send_message(&RendererMessage::FetchBatchStart {
            document,
            batch_id,
            request_count: requests.len() as u32,
        })?;
        for request in requests {
            self.send_fetch_request(batch_id, request)?;
        }
        self.fetches.register(document, batch_id, &streaming)?;
        Ok(Some(PendingFetchBatch {
            document,
            batch_id,
            expected,
        }))
    }

    fn send_fetch_request(
        &mut self,
        batch_id: u64,
        request: RendererFetchRequest,
    ) -> Result<(), String> {
        let request_id = request.head.request_id;
        if request.head.initiator.streams_response() {
            self.inbox.expect_fetch(request_id);
        }
        self.send_message(&RendererMessage::FetchRequestStart {
            batch_id,
            request: request.head,
        })?;
        self.send_renderer_chunks(
            request_id,
            &request.body,
            RendererMessage::FetchRequestChunk,
        )?;
        self.send_message(&RendererMessage::FetchRequestEnd(request_id))
    }

    pub(in crate::renderer_process::child) fn finish_fetch_batch(
        &mut self,
        pending: PendingFetchBatch,
    ) -> Result<Vec<BrowserFetchResponse>, String> {
        while !self.fetches.is_complete(&pending) && !self.stopping {
            let message = self
                .inbox
                .next_message()
                .map_err(|error| error.to_string())?;
            self.receive_while_fetching(pending.document, message)?;
        }
        if self.stopping {
            return Err("renderer is shutting down".into());
        }
        self.fetches.take(pending)
    }

    /// Handles what cannot wait for the batch, and defers the rest until it is complete.
    fn receive_while_fetching(
        &mut self,
        document: DocumentId,
        message: BrowserMessage,
    ) -> Result<(), String> {
        match message {
            BrowserMessage::Ping(token) => self.send_message(&RendererMessage::Pong(token)),
            BrowserMessage::Shutdown => self.shutdown(),
            BrowserMessage::CancelDocument(cancelled) if cancelled == document => {
                self.cancel_document_fetches(cancelled);
                Err("document was cancelled".into())
            }
            message @ (BrowserMessage::FetchResponseStart(_)
            | BrowserMessage::FetchResponseChunk(_)
            | BrowserMessage::FetchResponseEnd(_)
            | BrowserMessage::FetchResponseAbort(_)) => {
                if let Some(delivery) = self.handle_fetch_message(message)? {
                    self.pending_fetch_deliveries.push_back(delivery);
                }
                Ok(())
            }
            BrowserMessage::ProtocolFailure(_) => Err("browser rejected renderer IPC".into()),
            other => self.defer_while_fetching(other),
        }
    }

    pub(in crate::renderer_process::child) fn take_ready_fetch_batch(
        &mut self,
        pending: &mut PendingFetchBatch,
    ) -> Result<Vec<BrowserFetchResponse>, String> {
        self.fetches.take_completed(pending)
    }

    pub(super) fn handle_fetch_message(
        &mut self,
        message: BrowserMessage,
    ) -> Result<Option<ScriptFetchDelivery>, String> {
        let credit = self.fetches.buffered_credit(&message);
        let delivery = self.fetches.handle(message)?;
        if let Some((document, request_id, total)) = credit {
            self.consume_fetch(document, request_id, total)?;
        }
        Ok(delivery)
    }

    pub(in crate::renderer_process::child) fn consume_fetch(
        &mut self,
        document: DocumentId,
        request_id: u64,
        total: u32,
    ) -> Result<(), String> {
        self.writer
            .send_renderer(&RendererMessage::FetchResponseConsumed {
                document,
                request_id,
                total,
            })
            .map_err(|error| error.to_string())
    }

    pub(in crate::renderer_process::child) fn abort_fetch(
        &mut self,
        document: DocumentId,
        request_id: u64,
    ) -> Result<(), String> {
        self.writer
            .send_renderer(&RendererMessage::FetchRequestAbort {
                document,
                request_id,
            })
            .map_err(|error| error.to_string())
    }

    pub(in crate::renderer_process::child) fn cancel_document_fetches(
        &mut self,
        document: DocumentId,
    ) {
        self.fetches.cancel_document(document);
    }

    pub(in crate::renderer_process::child) fn retire_document_fetches(
        &mut self,
        document: DocumentId,
    ) -> Result<(), String> {
        for id in self.fetches.document_requests(document) {
            self.abort_fetch(document, id)?;
        }
        self.cancel_document_fetches(document);
        self.pending_fetch_deliveries.clear();
        Ok(())
    }

    fn defer_while_fetching(&mut self, message: BrowserMessage) -> Result<(), String> {
        if self
            .pending
            .back()
            .is_some_and(|pending| can_replace_deferred(pending, &message))
        {
            *self.pending.back_mut().expect("checked deferred message") = message;
            return Ok(());
        }
        if !has_deferred_capacity(&self.pending, &message) {
            return Err("renderer deferred-message queue exhausted".into());
        }
        self.pending.push_back(message);
        Ok(())
    }
}

/// Checks a batch and returns the identifiers of its requests.
fn validate_batch(
    document: DocumentId,
    requests: &[RendererFetchRequest],
) -> Result<HashSet<u64>, String> {
    if requests.len() > MAX_RENDERER_FETCH_REQUESTS_PER_BATCH
        || requests
            .iter()
            .any(|request| request.head.document != document)
    {
        return Err("renderer Fetch batch exceeded its contract".into());
    }
    let mut expected = HashSet::with_capacity(requests.len());
    for request in requests {
        request.validate().map_err(|error| error.to_string())?;
        if !expected.insert(request.head.request_id) {
            return Err("renderer Fetch batch contains duplicate request identifiers".into());
        }
    }
    Ok(expected)
}

fn has_deferred_capacity(pending: &VecDeque<BrowserMessage>, message: &BrowserMessage) -> bool {
    let state_transfer = is_state_transfer(message);
    let retained_in_class = pending
        .iter()
        .filter(|pending| is_state_transfer(pending) == state_transfer)
        .count();
    let limit = if state_transfer {
        MAX_DEFERRED_RENDERER_STATE_MESSAGES
    } else {
        MAX_DEFERRED_RENDERER_MESSAGES
    };
    retained_in_class < limit
}

fn is_state_transfer(message: &BrowserMessage) -> bool {
    matches!(
        message,
        BrowserMessage::CookieSnapshot(_)
            | BrowserMessage::StorageSync(_)
            | BrowserMessage::StorageSnapshotStart(_)
            | BrowserMessage::StorageSnapshotEntry(_)
            | BrowserMessage::StorageSnapshotEnd(_)
    )
}

fn can_replace_deferred(pending: &BrowserMessage, next: &BrowserMessage) -> bool {
    match (pending, next) {
        (
            BrowserMessage::Input(DocumentInput::Scroll(previous)),
            BrowserMessage::Input(DocumentInput::Scroll(next)),
        ) => previous.document == next.document,
        (
            BrowserMessage::Input(DocumentInput::Pointer(previous)),
            BrowserMessage::Input(DocumentInput::Pointer(next)),
        ) => {
            previous.document == next.document
                && previous.phase == crate::renderer_protocol::PointerPhase::Move
                && next.phase == crate::renderer_protocol::PointerPhase::Move
        }
        (
            BrowserMessage::ViewportChanged {
                document: previous, ..
            },
            BrowserMessage::ViewportChanged { document: next, .. },
        ) => previous == next,
        _ => false,
    }
}

#[cfg(test)]
#[path = "fetch/tests.rs"]
mod tests;
