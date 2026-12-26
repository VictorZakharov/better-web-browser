//! Messages between the browser and the scripts that own or use shared and service workers.

use super::*;
use crate::renderer_protocol::{WorkerServiceRequest, WorkerServiceUpdate};

impl ChildConnection {
    pub(in crate::renderer_process::child) fn send_worker_service_request(
        &mut self,
        request: WorkerServiceRequest,
    ) -> Result<(), String> {
        request.validate().map_err(|error| error.to_string())?;
        self.writer
            .send_renderer(&RendererMessage::WorkerServiceRequest(request))
            .map_err(|error| error.to_string())
    }

    pub(super) fn deliver_worker_service(
        &mut self,
        update: WorkerServiceUpdate,
    ) -> Result<(), String> {
        update.validate().map_err(|error| error.to_string())?;
        self.deliver_to_document(update.document, |runtime, connection| {
            runtime.deliver_worker_service(update, connection)
        })
    }
}
