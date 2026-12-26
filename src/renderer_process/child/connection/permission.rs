//! Document-scoped permission IPC.

use super::*;
use crate::renderer_protocol::{PermissionRequest, PermissionUpdate};

impl ChildConnection {
    pub(in crate::renderer_process::child) fn send_permission_request(
        &mut self,
        request: PermissionRequest,
    ) -> Result<(), String> {
        request.validate().map_err(|error| error.to_string())?;
        self.writer
            .send_renderer(&RendererMessage::PermissionRequest(request))
            .map_err(|error| error.to_string())
    }

    pub(super) fn deliver_permission_update(
        &mut self,
        update: PermissionUpdate,
    ) -> Result<(), String> {
        update.validate().map_err(|error| error.to_string())?;
        self.deliver_to_document(update.document, |runtime, connection| {
            runtime.deliver_permission_update(update, connection)
        })
    }
}
