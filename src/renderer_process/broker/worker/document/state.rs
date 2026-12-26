//! Cookie, policy and storage changes of a page, and its receipts for browser snapshots.

use super::*;
use crate::renderer_protocol::StateSnapshotApplied;

impl Broker {
    pub(super) fn process_state_message(
        &mut self,
        message: RendererMessage,
    ) -> Result<(), ProtocolError> {
        match message {
            RendererMessage::CookieMutation(mutation) => self.emit_current(
                mutation.document,
                mutation.validate(),
                RendererEvent::CookieMutation(mutation),
            ),
            RendererMessage::PolicyMutation(mutation) => self.emit_current(
                mutation.document,
                mutation.validate(),
                RendererEvent::PolicyMutation(mutation),
            ),
            RendererMessage::StorageMutation(request) => self.emit_current(
                request.document,
                request.validate(),
                RendererEvent::StorageMutation(request),
            ),
            RendererMessage::StateSnapshotApplied(applied) => self.accept_snapshot_receipt(applied),
            _ => Err(ProtocolError::InvalidPayload("renderer document message")),
        }
    }

    /// Publishes a change after checking it, but only for the active document.
    pub(super) fn emit_current(
        &mut self,
        document: DocumentId,
        valid: Result<(), ProtocolError>,
        event: RendererEvent,
    ) -> Result<(), ProtocolError> {
        if self.active_document != Some(document) {
            // Cancellation and pipe delivery can race. A well-formed mutation from the
            // replaced document has no authority, but it is not a renderer violation.
            return Ok(());
        }
        valid?;
        self.emit_event(event)
    }

    fn accept_snapshot_receipt(
        &mut self,
        applied: StateSnapshotApplied,
    ) -> Result<(), ProtocolError> {
        applied.validate()?;
        if self.active_document != Some(applied.document) {
            return Ok(());
        }
        let Some(outgoing) = self.outgoing_state_update.as_ref() else {
            // Cancellation can retire a document after the child has written its final
            // acknowledgement. With no browser transfer awaiting it, the stale receipt
            // grants no authority and can be discarded safely.
            return if self.active_document == Some(applied.document) {
                Err(ProtocolError::InvalidPayload(
                    "unsolicited state snapshot acknowledgement",
                ))
            } else {
                Ok(())
            };
        };
        if !outgoing.messages.is_empty() || outgoing.acknowledgement != applied {
            return Err(ProtocolError::InvalidPayload(
                "state snapshot acknowledgement",
            ));
        }
        self.outgoing_state_update = None;
        self.resources().state_updates.complete();
        Ok(())
    }
}
