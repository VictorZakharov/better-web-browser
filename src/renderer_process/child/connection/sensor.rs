//! Document-scoped browser sensor request and update delivery.

use super::*;
use crate::renderer_protocol::{SensorRequest, SensorUpdate};

impl ChildConnection {
    pub(in crate::renderer_process::child) fn send_sensor_request(
        &mut self,
        request: SensorRequest,
    ) -> Result<(), String> {
        request.validate().map_err(|error| error.to_string())?;
        self.writer
            .send_renderer(&RendererMessage::SensorRequest(request))
            .map_err(|error| error.to_string())
    }

    pub(super) fn deliver_sensor_update(&mut self, update: SensorUpdate) -> Result<(), String> {
        update.validate().map_err(|error| error.to_string())?;
        self.deliver_to_document(update.document, |runtime, connection| {
            runtime.deliver_sensor_update(update, connection)
        })
    }
}
