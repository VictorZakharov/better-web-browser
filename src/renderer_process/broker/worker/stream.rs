//! Broker-side ordering, quotas, and stale-document filtering for Fetch streams.

use super::*;
use crate::limits::{
    MAX_FETCH_STREAM_CHUNK_BYTES, MAX_RENDERER_FETCH_STREAM_BYTES, MAX_RESPONSE_BODY_BYTES,
};
use crate::renderer_protocol::FetchResponseResult;
use crate::renderer_protocol::RendererFetchRequest;

pub(super) struct OutgoingFetch {
    offset: usize,
    allows_body: bool,
    streaming: bool,
}

impl Broker {
    pub(super) fn process_permission_updates(&mut self) {
        if self
            .resources()
            .permission_overflow
            .load(std::sync::atomic::Ordering::Acquire)
        {
            self.protocol_failure("renderer Permissions control mailbox overflow".into());
            return;
        }
        for _ in 0..crate::limits::MAX_QUEUED_FETCH_STREAM_CHUNKS {
            if !self.writer().has_page_command_capacity() {
                break;
            }
            let update = match self.resources().permission_updates.try_recv() {
                Ok(update) => update,
                Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
            };
            if self.active_document != Some(update.document) {
                continue;
            }
            if let Err(error) = self
                .writer()
                .send_browser(&BrowserMessage::PermissionUpdate(update))
            {
                self.protocol_failure(error.to_string());
                break;
            }
        }
    }

    pub(super) fn process_database_events(&mut self) {
        if self
            .resources()
            .database_overflow
            .load(std::sync::atomic::Ordering::Acquire)
        {
            self.protocol_failure("renderer IndexedDB response mailbox overflow".into());
            return;
        }
        for _ in 0..crate::limits::MAX_QUEUED_FETCH_STREAM_CHUNKS {
            if !self.writer().has_page_command_capacity() {
                break;
            }
            let event = match self.resources().database_events.try_recv() {
                Ok(event) => event,
                Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
            };
            self.resources().database_queued_bytes.fetch_sub(
                super::super::stream::database::queued_size(&event),
                std::sync::atomic::Ordering::AcqRel,
            );
            if self.active_document != Some(event.document) {
                continue;
            }
            let result = event
                .validate()
                .map_err(|error| error.to_string())
                .and_then(|_| {
                    self.writer()
                        .send_browser(&BrowserMessage::DatabaseEvent(event))
                        .map_err(|error| error.to_string())
                });
            if let Err(error) = result {
                self.protocol_failure(error);
                break;
            }
        }
    }

    pub(super) fn process_notification_updates(&mut self) {
        if self
            .resources()
            .notification_overflow
            .load(std::sync::atomic::Ordering::Acquire)
        {
            self.protocol_failure("renderer Notification control mailbox overflow".into());
            return;
        }
        for _ in 0..crate::limits::MAX_QUEUED_FETCH_STREAM_CHUNKS {
            if !self.writer().has_page_command_capacity() {
                break;
            }
            let update = match self.resources().notification_updates.try_recv() {
                Ok(update) => update,
                Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
            };
            if self.active_document != Some(update.document) {
                continue;
            }
            let result = update
                .validate()
                .map_err(|error| error.to_string())
                .and_then(|_| {
                    self.writer()
                        .send_browser(&BrowserMessage::NotificationUpdate(update))
                        .map_err(|error| error.to_string())
                });
            if let Err(error) = result {
                self.protocol_failure(error);
                break;
            }
        }
    }

    pub(super) fn process_geolocation_updates(&mut self) {
        if self
            .resources()
            .geolocation_overflow
            .load(std::sync::atomic::Ordering::Acquire)
        {
            self.protocol_failure("renderer Geolocation control mailbox overflow".into());
            return;
        }
        for _ in 0..crate::limits::MAX_QUEUED_FETCH_STREAM_CHUNKS {
            if !self.writer().has_page_command_capacity() {
                break;
            }
            let update = match self.resources().geolocation_updates.try_recv() {
                Ok(update) => update,
                Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
            };
            if self.active_document != Some(update.document) {
                continue;
            }
            let result = update
                .validate()
                .map_err(|error| error.to_string())
                .and_then(|_| {
                    self.writer()
                        .send_browser(&BrowserMessage::GeolocationUpdate(update))
                        .map_err(|error| error.to_string())
                });
            if let Err(error) = result {
                self.protocol_failure(error);
                break;
            }
        }
    }

    pub(super) fn process_media_device_updates(&mut self) {
        if self
            .resources()
            .media_device_overflow
            .load(std::sync::atomic::Ordering::Acquire)
        {
            self.protocol_failure("renderer MediaDevices control mailbox overflow".into());
            return;
        }
        for _ in 0..crate::limits::MAX_QUEUED_FETCH_STREAM_CHUNKS {
            if !self.writer().has_page_command_capacity() {
                break;
            }
            let update = match self.resources().media_device_updates.try_recv() {
                Ok(update) => update,
                Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
            };
            if self.active_document != Some(update.document) {
                continue;
            }
            let result = update
                .validate()
                .map_err(|error| error.to_string())
                .and_then(|_| {
                    self.writer()
                        .send_browser(&BrowserMessage::MediaDeviceUpdate(update))
                        .map_err(|error| error.to_string())
                });
            if let Err(error) = result {
                self.protocol_failure(error);
                break;
            }
        }
    }

    pub(super) fn process_sensor_updates(&mut self) {
        if self
            .resources()
            .sensor_overflow
            .load(std::sync::atomic::Ordering::Acquire)
        {
            self.protocol_failure("renderer Sensor control mailbox overflow".into());
            return;
        }
        for _ in 0..crate::limits::MAX_QUEUED_FETCH_STREAM_CHUNKS {
            if !self.writer().has_page_command_capacity() {
                break;
            }
            let queued = match self.resources().sensor_updates.try_recv() {
                Ok(update) => update,
                Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
            };
            if self.active_document != Some(queued.update.document) {
                continue;
            }
            let result = queued.forward_if_current(|update| {
                update.validate().map_err(|error| error.to_string())?;
                self.writer()
                    .send_browser(&BrowserMessage::SensorUpdate(update.clone()))
                    .map_err(|error| error.to_string())
            });
            if let Err(error) = result {
                self.protocol_failure(error);
                break;
            }
        }
    }

    pub(super) fn process_clipboard_updates(&mut self) {
        if self
            .resources()
            .clipboard_overflow
            .load(std::sync::atomic::Ordering::Acquire)
        {
            self.protocol_failure("renderer Clipboard control mailbox overflow".into());
            return;
        }
        for _ in 0..crate::limits::MAX_QUEUED_FETCH_STREAM_CHUNKS {
            if !self.writer().has_page_command_capacity() {
                break;
            }
            let update = match self.resources().clipboard_updates.try_recv() {
                Ok(update) => update,
                Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
            };
            if self.active_document != Some(update.document) {
                continue;
            }
            let result = update
                .validate()
                .map_err(|error| error.to_string())
                .and_then(|_| {
                    self.writer()
                        .send_browser(&BrowserMessage::ClipboardUpdate(update))
                        .map_err(|error| error.to_string())
                });
            if let Err(error) = result {
                self.protocol_failure(error);
                break;
            }
        }
    }

    pub(super) fn process_credential_updates(&mut self) {
        if self
            .resources()
            .credential_overflow
            .load(std::sync::atomic::Ordering::Acquire)
        {
            self.protocol_failure("renderer Credential control mailbox overflow".into());
            return;
        }
        for _ in 0..crate::limits::MAX_QUEUED_FETCH_STREAM_CHUNKS {
            if !self.writer().has_page_command_capacity() {
                break;
            }
            let update = match self.resources().credential_updates.try_recv() {
                Ok(update) => update,
                Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
            };
            if self.active_document != Some(update.document) {
                continue;
            }
            let result = update
                .validate()
                .map_err(|error| error.to_string())
                .and_then(|_| {
                    self.writer()
                        .send_browser(&BrowserMessage::CredentialUpdate(update))
                        .map_err(|error| error.to_string())
                });
            if let Err(error) = result {
                self.protocol_failure(error);
                break;
            }
        }
    }

    pub(super) fn process_device_updates(&mut self) {
        while self.writer().has_page_command_capacity() {
            let Ok(update) = self.resources().device_updates.try_recv() else {
                break;
            };
            if self.active_document != Some(update.document) {
                continue;
            }
            // The sink has validated it.
            let message = BrowserMessage::DeviceUpdate(update);
            if let Err(error) = self.writer().send_browser(&message) {
                self.protocol_failure(error.to_string());
                break;
            }
        }
    }

    pub(super) fn register_fetch_response_policies(
        &mut self,
        requests: &[RendererFetchRequest],
    ) -> Result<(), ProtocolError> {
        for request in requests {
            self.resources()
                .fetch_flow
                .register(
                    request.head.document,
                    request.head.request_id,
                    request.head.initiator.streams_response(),
                )
                .map_err(|_| ProtocolError::InvalidPayload("duplicate Fetch flow identity"))?;
            if crate::renderer_process::broker::flow::uses_priority_lane(request.head.destination) {
                self.resources()
                    .fetch_flow
                    .mark_prioritized(request.head.document, request.head.request_id);
            }
            if self
                .fetch_response_streaming
                .insert(
                    request.head.request_id,
                    request.head.initiator.streams_response(),
                )
                .is_some()
            {
                return Err(ProtocolError::InvalidPayload(
                    "renderer reused a pending Fetch response identifier",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn process_fetch_stream(&mut self) {
        for _ in 0..crate::limits::MAX_QUEUED_FETCH_STREAM_CHUNKS {
            if !self.writer().has_background_command_capacity() {
                break;
            }
            // Stylesheet and script responses go first and do not use up the turn; see `process_streams`.
            let resources = self.resources();
            let (event, prioritized) = match resources.priority_stream.try_recv() {
                Ok(event) => (event, true),
                Err(_) => match resources
                    .fetch_responses
                    .try_recv()
                    .or_else(|_| resources.fetch_stream.try_recv())
                {
                    Ok(event) => (event, false),
                    Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
                },
            };
            if !prioritized {
                self.fetch_turn = self.fetch_turn.saturating_sub(1);
            }
            if let Err(error) = self.process_fetch_stream_event(event) {
                self.protocol_failure(error);
                break;
            }
        }
    }

    fn process_fetch_stream_event(&mut self, event: FetchStreamEvent) -> Result<(), String> {
        match event {
            FetchStreamEvent::Speech(update) => {
                if self.active_document == Some(update.document) {
                    update.validate().map_err(|error| error.to_string())?;
                    self.writer()
                        .send_browser(&BrowserMessage::SpeechUpdate(update))
                        .map_err(|error| error.to_string())?;
                }
            }
            FetchStreamEvent::Notification(update) => {
                if self.active_document == Some(update.document) {
                    update.validate().map_err(|error| error.to_string())?;
                    self.writer()
                        .send_browser(&BrowserMessage::NotificationUpdate(update))
                        .map_err(|error| error.to_string())?;
                }
            }
            FetchStreamEvent::WebSocket(event) => {
                if self.active_document == Some(event.document) {
                    event.validate().map_err(|error| error.to_string())?;
                    self.writer()
                        .send_browser(&BrowserMessage::WebSocketEvent(event))
                        .map_err(|error| error.to_string())?;
                }
            }
            FetchStreamEvent::Start { document, head } => {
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
                self.writer()
                    .send_browser(&BrowserMessage::FetchResponseStart(head))
                    .map_err(|error| error.to_string())?;
                self.outgoing_fetch.insert(
                    request_id,
                    OutgoingFetch {
                        offset: 0,
                        allows_body,
                        streaming,
                    },
                );
            }
            FetchStreamEvent::Chunk { document, chunk } => {
                if self.active_document != Some(document) {
                    return Ok(());
                }
                let outgoing = self
                    .outgoing_fetch
                    .get_mut(&chunk.transfer_id)
                    .ok_or_else(|| "unsolicited Fetch response stream chunk".to_string())?;
                let next = outgoing
                    .offset
                    .checked_add(chunk.bytes.len())
                    .ok_or_else(|| "Fetch response stream length overflow".to_string())?;
                if !outgoing.allows_body
                    || chunk.offset as usize != outgoing.offset
                    || chunk.bytes.is_empty()
                    || chunk.bytes.len() > MAX_FETCH_STREAM_CHUNK_BYTES
                    || next
                        > if outgoing.streaming {
                            MAX_RENDERER_FETCH_STREAM_BYTES
                        } else {
                            MAX_RESPONSE_BODY_BYTES
                        }
                {
                    return Err("Fetch response stream chunk violated its contract".into());
                }
                outgoing.offset = next;
                self.writer()
                    .send_browser(&BrowserMessage::FetchResponseChunk(chunk))
                    .map_err(|error| error.to_string())?;
            }
            FetchStreamEvent::End { document, end } => {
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
                self.writer()
                    .send_browser(&BrowserMessage::FetchResponseEnd(end))
                    .map_err(|error| error.to_string())?;
            }
            FetchStreamEvent::Abort { document, abort } => {
                self.resources()
                    .fetch_flow
                    .retire(document, abort.request_id);
                if self.active_document != Some(document) {
                    return Ok(());
                }
                if self.outgoing_fetch.remove(&abort.request_id).is_none() {
                    return Err("unsolicited Fetch response stream abort".into());
                }
                self.writer()
                    .send_browser(&BrowserMessage::FetchResponseAbort(abort))
                    .map_err(|error| error.to_string())?;
            }
        }
        Ok(())
    }
}
