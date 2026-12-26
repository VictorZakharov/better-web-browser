//! Document-scoped browser Clipboard requests and replies.

use super::*;
use crate::renderer_protocol::{ClipboardRequest, ClipboardUpdate};

impl ChildConnection {
    pub(in crate::renderer_process::child) fn send_clipboard_request(
        &mut self,
        request: ClipboardRequest,
    ) -> Result<(), String> {
        request.validate().map_err(|error| error.to_string())?;
        self.writer
            .send_renderer(&RendererMessage::ClipboardRequest(request))
            .map_err(|error| error.to_string())
    }

    pub(super) fn deliver_clipboard_update(
        &mut self,
        update: ClipboardUpdate,
    ) -> Result<(), String> {
        update.validate().map_err(|error| error.to_string())?;
        self.deliver_to_document(update.document, |runtime, connection| {
            runtime.deliver_clipboard_update(update, connection)
        })
    }
}
