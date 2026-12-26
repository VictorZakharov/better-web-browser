//! Panic containment and lifecycle for work performed by the active document.

use super::{ChildConnection, IncomingDocument, ScriptFetchDelivery};
use crate::limits::{MAX_RESPONSE_BODY_BYTES, MAX_SCRIPT_LOOP_ITERATIONS};
use crate::renderer_process::child::document::{
    AdvanceResult, DocumentRuntime, LoadResult, RendererTextSystem,
};
use crate::renderer_protocol::{
    DocumentId, DocumentStart, DocumentState, FullscreenResponse, NavigationCause,
    NavigationDisposition, PresentationAcknowledgement, RendererMessage, TransferAssembler,
    TransferChunk,
};
use std::time::Duration;

impl ChildConnection {
    pub(super) fn send_document_update(&mut self, update: AdvanceResult) -> Result<(), String> {
        match update {
            AdvanceResult::EncodingRestart => Err("unsettled encoding restart".into()),
            AdvanceResult::Presentation(presentation) => self.send_presentation(presentation),
            AdvanceResult::Runtime(update) => {
                self.send_message(&RendererMessage::RuntimeUpdate(update))
            }
        }
    }
    pub(super) fn complete_document_resource_preloads(&mut self) -> Result<(), String> {
        let Some(mut runtime) = self.document.take() else {
            return Ok(());
        };
        let document = runtime.id();
        let finished = self.guard(document, |connection| {
            runtime.finish_completed_resource_preloads(connection)
        })?;
        let Some(update) = finished else {
            return Ok(());
        };
        if let Some(update) = update {
            self.send_message(&RendererMessage::RuntimeUpdate(Box::new(update)))?;
        }
        self.keep_document(runtime);
        Ok(())
    }

    pub(super) fn deliver_script_fetch(
        &mut self,
        delivery: ScriptFetchDelivery,
    ) -> Result<(), String> {
        let document = delivery.document();
        let Some(mut runtime) = self.take_document(document) else {
            return Ok(());
        };
        let delivered = self.guard(document, |connection| {
            runtime.deliver_script_fetch(delivery, connection)
        })?;
        let Some(update) = delivered else {
            return Ok(());
        };
        match update {
            Some(AdvanceResult::EncodingRestart) => {
                let result = runtime.restart_encoding(self);
                return self.install_streamed_document(document, result);
            }
            Some(update) => self.send_document_update(update)?,
            None => {}
        }
        self.keep_document(runtime);
        Ok(())
    }

    pub(super) fn begin_document(&mut self, start: DocumentStart) -> Result<(), String> {
        start.validate().map_err(|error| error.to_string())?;
        let document = start.document;
        if self.incoming_document.is_some() || self.document.is_some() {
            return Err("renderer already owns a document".into());
        }
        self.failed_document = None;
        self.incoming_document = Some(IncomingDocument {
            decoder: None,
            body: TransferAssembler::new(
                start.document.get(),
                start.body_length as usize,
                MAX_RESPONSE_BODY_BYTES,
            )
            .map_err(|error| error.to_string())?,
            state: super::IncomingDocumentState::new(start.document),
            start,
        });
        self.activate_graph_pcm(document);
        self.retire_streams();
        Ok(())
    }

    pub(super) fn document_chunk(&mut self, chunk: TransferChunk) -> Result<(), String> {
        if self.streaming_document.is_some() {
            return self.navigation_chunk(chunk);
        }
        self.incoming_document
            .as_mut()
            .ok_or_else(|| "unsolicited document chunk".to_string())?
            .body
            .push(chunk)
            .map_err(|error| error.to_string())
    }

    pub(super) fn finish_document(&mut self, document: DocumentId) -> Result<(), String> {
        if self.streaming_document.is_some() {
            return self.navigation_end(document);
        }
        let (start, state, body) = self.take_incoming_document(document)?;
        let text = self
            .prepared_text
            .take()
            .unwrap_or_else(|| RendererTextSystem::new(start.viewport.dpi));
        let loaded = self.guard(document, |connection| {
            DocumentRuntime::load(start, state, body, connection, text)
        })?;
        match loaded {
            Some(LoadResult::Ready(runtime, presentation)) => {
                self.send_document_update(presentation)?;
                self.document = Some(*runtime);
            }
            Some(LoadResult::Navigate(url, text)) => {
                self.retire_graph_pcm(document);
                self.prepared_text = Some(*text);
                self.send_message(&RendererMessage::NavigationRequested {
                    document,
                    url,
                    disposition: NavigationDisposition::CurrentTab,
                    cause: NavigationCause::Redirect,
                })?;
            }
            None => {}
        }
        Ok(())
    }

    fn take_incoming_document(
        &mut self,
        document: DocumentId,
    ) -> Result<(DocumentStart, DocumentState, Vec<u8>), String> {
        let incoming = self
            .incoming_document
            .take()
            .ok_or_else(|| "unsolicited document completion".to_string())?;
        if incoming.start.document != document {
            return Err("document completion identity mismatch".into());
        }
        let body = incoming
            .body
            .finish(document.get())
            .map_err(|error| error.to_string())?;
        let state = incoming.state.finish()?;
        Ok((incoming.start, state, body))
    }

    pub(super) fn advance_document(
        &mut self,
        document: DocumentId,
        elapsed_micros: u64,
        max_callbacks: u32,
    ) -> Result<(), String> {
        self.deliver_peer_video(document)?;
        self.advance_document_with_clock(document, elapsed_micros, max_callbacks, true)
    }

    pub(super) fn advance_document_with_clock(
        &mut self,
        document: DocumentId,
        elapsed_micros: u64,
        max_callbacks: u32,
        clock_advanced: bool,
    ) -> Result<(), String> {
        let Some(mut runtime) = self.take_document(document) else {
            return Ok(());
        };
        let elapsed = Duration::from_micros(elapsed_micros.min(60_000_000));
        let max_callbacks = max_callbacks.min(MAX_SCRIPT_LOOP_ITERATIONS as u32);
        let advanced = self.guard(document, |connection| {
            runtime.advance(elapsed, max_callbacks, connection)
        })?;
        let Some(mut advanced) = advanced else {
            return Ok(());
        };
        match &mut advanced {
            AdvanceResult::EncodingRestart => {
                let result = runtime.restart_encoding(self);
                return self.install_streamed_document(document, result);
            }
            AdvanceResult::Presentation(presentation) => {
                presentation.clock_advanced = clock_advanced;
            }
            AdvanceResult::Runtime(update) => update.clock_advanced = clock_advanced,
        }
        self.send_document_update(advanced)?;
        self.keep_document(runtime);
        Ok(())
    }

    pub(super) fn resize_document(
        &mut self,
        document: DocumentId,
        viewport: crate::renderer_protocol::PresentedViewport,
    ) -> Result<(), String> {
        let Some(mut runtime) = self.take_document(document) else {
            return Ok(());
        };
        let resized = self.guard(document, |connection| runtime.resize(viewport, connection))?;
        if let Some(presentation) = resized {
            self.send_document_update(presentation)?;
            self.document = Some(runtime);
        }
        Ok(())
    }

    pub(super) fn fullscreen_response(
        &mut self,
        response: FullscreenResponse,
    ) -> Result<(), String> {
        let response = response.validate().map_err(|error| error.to_string())?;
        self.deliver_to_document(response.document, |runtime, connection| {
            runtime.apply_fullscreen_response(response, connection)
        })
    }

    pub(super) fn pointer_lock_response(
        &mut self,
        response: crate::renderer_protocol::PointerLockResponse,
    ) -> Result<(), String> {
        let response = response.validate().map_err(|error| error.to_string())?;
        self.deliver_to_document(response.document, |runtime, connection| {
            runtime.apply_pointer_lock_response(response, connection)
        })
    }

    pub(super) fn acknowledge_presentation(
        &mut self,
        acknowledgement: PresentationAcknowledgement,
    ) -> Result<(), String> {
        let Some(runtime) = self.document.as_mut() else {
            return Ok(());
        };
        if runtime.id() == acknowledgement.document {
            runtime.acknowledge_presentation(acknowledgement)?;
        }
        Ok(())
    }
}

pub(super) fn panic_detail(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        format!("document task panicked: {message}")
    } else if let Some(message) = payload.downcast_ref::<String>() {
        format!("document task panicked: {message}")
    } else {
        "document task panicked".into()
    }
}
