//! Document-scoped browser notification request and update delivery.

use super::*;
use crate::renderer_protocol::{NotificationRequest, NotificationUpdate};

impl ChildConnection {
    pub(in crate::renderer_process::child) fn send_notification_request(
        &mut self,
        request: NotificationRequest,
    ) -> Result<(), String> {
        request.validate().map_err(|error| error.to_string())?;
        self.writer
            .send_renderer(&RendererMessage::NotificationRequest(request))
            .map_err(|error| error.to_string())
    }

    pub(super) fn deliver_notification_update(
        &mut self,
        update: NotificationUpdate,
    ) -> Result<(), String> {
        update.validate().map_err(|error| error.to_string())?;
        self.deliver_to_document(update.document, |runtime, connection| {
            runtime.deliver_notification_update(update, connection)
        })
    }
}
