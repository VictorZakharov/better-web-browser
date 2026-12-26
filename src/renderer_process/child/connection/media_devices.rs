//! Document-scoped browser MediaDevices requests and updates.

use super::*;
use crate::renderer_protocol::{MediaDeviceRequest, MediaDeviceUpdate};

impl ChildConnection {
    pub(in crate::renderer_process::child) fn send_media_device_request(
        &mut self,
        request: MediaDeviceRequest,
    ) -> Result<(), String> {
        request.validate().map_err(|error| error.to_string())?;
        self.writer
            .send_renderer(&RendererMessage::MediaDeviceRequest(request))
            .map_err(|error| error.to_string())
    }

    pub(super) fn deliver_media_device_update(
        &mut self,
        update: MediaDeviceUpdate,
    ) -> Result<(), String> {
        update.validate().map_err(|error| error.to_string())?;
        self.deliver_to_document(update.document, |runtime, connection| {
            runtime.deliver_media_device_update(update, connection)
        })
    }
}
