//! Forwarding of Fetch response streams to the renderer, and the limits each one keeps.

use super::*;
use crate::limits::{
    MAX_FETCH_STREAM_CHUNK_BYTES, MAX_RENDERER_FETCH_STREAM_BYTES, MAX_RESPONSE_BODY_BYTES,
};
use crate::renderer_protocol::{
    FetchResponseAbort, FetchResponseEnd, FetchResponseHead, FetchResponseResult, TransferChunk,
};

pub(in crate::renderer_process::broker::worker) struct OutgoingFetch {
    offset: usize,
    allows_body: bool,
    streaming: bool,
}

impl OutgoingFetch {
    fn accept_chunk(&mut self, chunk: &TransferChunk) -> Result<(), String> {
        let next = self
            .offset
            .checked_add(chunk.bytes.len())
            .ok_or_else(|| "Fetch response stream length overflow".to_string())?;
        if !self.allows_body
            || chunk.offset as usize != self.offset
            || chunk.bytes.is_empty()
            || chunk.bytes.len() > MAX_FETCH_STREAM_CHUNK_BYTES
            || next > self.maximum_bytes()
        {
            return Err("Fetch response stream chunk violated its contract".into());
        }
        self.offset = next;
        Ok(())
    }

    fn maximum_bytes(&self) -> usize {
        if self.streaming {
            MAX_RENDERER_FETCH_STREAM_BYTES
        } else {
            MAX_RESPONSE_BODY_BYTES
        }
    }
}

impl Broker {
    pub(super) fn process_fetch_stream_event(
        &mut self,
        event: FetchStreamEvent,
    ) -> Result<(), String> {
        match event {
            FetchStreamEvent::Speech(update) => self.forward_update(
                update.document,
                update.validate(),
                &BrowserMessage::SpeechUpdate(update),
            ),
            FetchStreamEvent::Notification(update) => self.forward_update(
                update.document,
                update.validate(),
                &BrowserMessage::NotificationUpdate(update),
            ),
            FetchStreamEvent::WebSocket(event) => self.forward_update(
                event.document,
                event.validate(),
                &BrowserMessage::WebSocketEvent(event),
            ),
            FetchStreamEvent::Start { document, head } => self.start_fetch_response(document, head),
            FetchStreamEvent::Chunk { document, chunk } => {
                self.forward_fetch_chunk(document, chunk)
            }
            FetchStreamEvent::End { document, end } => self.end_fetch_response(document, end),
            FetchStreamEvent::Abort { document, abort } => {
                self.abort_fetch_response(document, abort)
            }
        }
    }

    /// Forwards an update of the active document; one of a replaced document is stale.
    fn forward_update(
        &self,
        document: DocumentId,
        valid: Result<(), ProtocolError>,
        message: &BrowserMessage,
    ) -> Result<(), String> {
        if self.active_document != Some(document) {
            return Ok(());
        }
        valid.map_err(|error| error.to_string())?;
        self.send_browser(message)
    }

    fn send_browser(&self, message: &BrowserMessage) -> Result<(), String> {
        self.writer()
            .send_browser(message)
            .map_err(|error| error.to_string())
    }

    fn start_fetch_response(
        &mut self,
        document: DocumentId,
        head: FetchResponseHead,
    ) -> Result<(), String> {
        if self.active_document != Some(document) {
            return Ok(());
        }
        let request_id = head.request_id;
        if request_id == 0 || self.outgoing_fetch.contains_key(&request_id) {
            return Err("duplicate Fetch response stream".into());
        }
        let streaming = self
            .fetch_response_streaming
            .remove(&request_id)
            .ok_or_else(|| "browser returned an unrequested Fetch response".to_string())?;
        let allows_body = matches!(head.result, FetchResponseResult::Success { .. });
        self.send_browser(&BrowserMessage::FetchResponseStart(head))?;
        self.outgoing_fetch.insert(
            request_id,
            OutgoingFetch {
                offset: 0,
                allows_body,
                streaming,
            },
        );
        Ok(())
    }

    fn forward_fetch_chunk(
        &mut self,
        document: DocumentId,
        chunk: TransferChunk,
    ) -> Result<(), String> {
        if self.active_document != Some(document) {
            return Ok(());
        }
        let outgoing = self
            .outgoing_fetch
            .get_mut(&chunk.transfer_id)
            .ok_or_else(|| "unsolicited Fetch response stream chunk".to_string())?;
        outgoing.accept_chunk(&chunk)?;
        self.send_browser(&BrowserMessage::FetchResponseChunk(chunk))
    }

    fn end_fetch_response(
        &mut self,
        document: DocumentId,
        end: FetchResponseEnd,
    ) -> Result<(), String> {
        self.resources().fetch_flow.retire(document, end.request_id);
        if self.active_document != Some(document) {
            return Ok(());
        }
        let outgoing = self
            .outgoing_fetch
            .remove(&end.request_id)
            .ok_or_else(|| "unsolicited Fetch response stream end".to_string())?;
        if outgoing.offset != end.total_length as usize {
            return Err("Fetch response stream total length mismatch".into());
        }
        self.send_browser(&BrowserMessage::FetchResponseEnd(end))
    }

    fn abort_fetch_response(
        &mut self,
        document: DocumentId,
        abort: FetchResponseAbort,
    ) -> Result<(), String> {
        self.resources()
            .fetch_flow
            .retire(document, abort.request_id);
        if self.active_document != Some(document) {
            return Ok(());
        }
        if self.outgoing_fetch.remove(&abort.request_id).is_none() {
            return Err("unsolicited Fetch response stream abort".into());
        }
        self.send_browser(&BrowserMessage::FetchResponseAbort(abort))
    }
}
