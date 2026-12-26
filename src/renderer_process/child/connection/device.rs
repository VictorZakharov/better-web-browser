//! Document-scoped browser Device requests and replies.

use super::*;
use crate::renderer_protocol::{DeviceRequest, DeviceUpdate};

impl ChildConnection {
    pub(in crate::renderer_process::child) fn send_device_request(
        &mut self,
        request: DeviceRequest,
    ) -> Result<(), String> {
        request.validate().map_err(|error| error.to_string())?;
        self.writer
            .send_renderer(&RendererMessage::DeviceRequest(request))
            .map_err(|error| error.to_string())
    }

    pub(super) fn deliver_device_update(&mut self, update: DeviceUpdate) -> Result<(), String> {
        update.validate().map_err(|error| error.to_string())?;
        self.deliver_to_document(update.document, |runtime, connection| {
            runtime.deliver_device_update(update, connection)
        })
    }
}
