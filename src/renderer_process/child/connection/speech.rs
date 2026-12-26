//! Document-scoped speech command and update delivery.

use super::*;
use crate::renderer_protocol::{SpeechRequest, SpeechUpdate};

impl ChildConnection {
    pub(in crate::renderer_process::child) fn send_speech_request(
        &mut self,
        request: SpeechRequest,
    ) -> Result<(), String> {
        request.validate().map_err(|error| error.to_string())?;
        self.writer
            .send_renderer(&RendererMessage::SpeechRequest(request))
            .map_err(|error| error.to_string())
    }

    pub(super) fn deliver_speech_update(&mut self, update: SpeechUpdate) -> Result<(), String> {
        update.validate().map_err(|error| error.to_string())?;
        self.deliver_to_document(update.document, |runtime, connection| {
            runtime.deliver_speech_update(update, connection)
        })
    }
}
