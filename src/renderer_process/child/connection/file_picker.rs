//! Document-bound file picker request and reply forwarding.

use super::*;
use crate::renderer_protocol::{FilePickerRequest, FilePickerUpdate};

impl ChildConnection {
    pub(in crate::renderer_process::child) fn send_file_picker_request(
        &mut self,
        request: FilePickerRequest,
    ) -> Result<(), String> {
        request.validate().map_err(|error| error.to_string())?;
        self.writer
            .send_renderer(&RendererMessage::FilePickerRequest(request))
            .map_err(|error| error.to_string())
    }

    pub(super) fn deliver_file_picker_update(
        &mut self,
        update: FilePickerUpdate,
    ) -> Result<(), String> {
        update.validate().map_err(|error| error.to_string())?;
        self.deliver_to_document(update.document(), |runtime, connection| {
            runtime.deliver_file_picker_update(update, connection)
        })
    }
}
