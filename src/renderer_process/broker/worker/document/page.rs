//! Page progress, failures and what a page asks of its tab.

use super::*;

impl Broker {
    pub(super) fn process_page_message(
        &mut self,
        message: RendererMessage,
    ) -> Result<(), ProtocolError> {
        match message {
            RendererMessage::RuntimeUpdate(update) => {
                self.emit_active(update.document, RendererEvent::RuntimeUpdate(update))
            }
            RendererMessage::DocumentFailed { document, detail } => {
                self.fail_document(document, detail)
            }
            RendererMessage::NavigationRequested {
                document,
                url,
                disposition,
                cause,
            } => {
                if self.active_document == Some(document) {
                    self.document_load_deadline = None;
                }
                self.emit_active(
                    document,
                    RendererEvent::NavigationRequested {
                        document,
                        url,
                        disposition,
                        cause,
                    },
                )
            }
            RendererMessage::ScrollCompleted { document, sequence } => self.emit_active(
                document,
                RendererEvent::ScrollCompleted { document, sequence },
            ),
            RendererMessage::TextSelectionUpdate(update) => {
                update.validate()?;
                self.emit_active(update.document, RendererEvent::TextSelectionUpdate(update))
            }
            _ => self.process_page_request(message),
        }
    }

    fn process_page_request(&mut self, message: RendererMessage) -> Result<(), ProtocolError> {
        match message {
            RendererMessage::PointerCursor(result) => {
                let result = result.validate()?;
                self.emit_active(result.document, RendererEvent::PointerCursor(result))
            }
            RendererMessage::FullscreenRequest(request) => {
                let request = request.validate()?;
                self.emit_active(
                    request.document,
                    RendererEvent::FullscreenRequested(request),
                )
            }
            RendererMessage::PointerLockRequest(request) => {
                let request = request.validate()?;
                self.emit_active(
                    request.document,
                    RendererEvent::PointerLockRequested(request),
                )
            }
            RendererMessage::WakeLockRequest(request) => {
                let request = request.validate()?;
                self.emit_active(request.document, RendererEvent::WakeLockRequested(request))
            }
            _ => Err(ProtocolError::InvalidPayload("renderer document message")),
        }
    }

    fn fail_document(&mut self, document: DocumentId, detail: String) -> Result<(), ProtocolError> {
        if self.active_document != Some(document) {
            return Ok(());
        }
        // Retire browser-to-renderer work before publishing the failure to the UI;
        // otherwise the UI can enqueue a state correction for a runtime already gone.
        self.document_load_deadline = None;
        self.active_document = None;
        self.retired_document = None;
        self.outgoing_fetch.clear();
        self.resources().fetch_flow.clear();
        self.fetch_response_streaming.clear();
        self.resources().state_updates.discard_document(document);
        if self
            .outgoing_state_update
            .as_ref()
            .is_some_and(|update| update.document == document)
        {
            self.outgoing_state_update = None;
            self.resources().state_updates.complete();
        }
        self.emit_event(RendererEvent::DocumentFailed { document, detail })
    }
}
