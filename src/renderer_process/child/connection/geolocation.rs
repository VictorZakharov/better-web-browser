//! Document-scoped browser Geolocation requests and updates.

use super::*;
use crate::renderer_protocol::{GeolocationRequest, GeolocationUpdate};

impl ChildConnection {
    pub(in crate::renderer_process::child) fn send_geolocation_request(
        &mut self,
        request: GeolocationRequest,
    ) -> Result<(), String> {
        request.validate().map_err(|error| error.to_string())?;
        self.writer
            .send_renderer(&RendererMessage::GeolocationRequest(request))
            .map_err(|error| error.to_string())
    }

    pub(super) fn deliver_geolocation_update(
        &mut self,
        update: GeolocationUpdate,
    ) -> Result<(), String> {
        update.validate().map_err(|error| error.to_string())?;
        self.deliver_to_document(update.document, |runtime, connection| {
            runtime.deliver_geolocation_update(update, connection)
        })
    }
}
