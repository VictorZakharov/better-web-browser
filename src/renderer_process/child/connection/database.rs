//! Guarded document-scoped IndexedDB result delivery.
use super::*;
use crate::renderer_protocol::{DatabaseCommand, DatabaseEvent};

impl ChildConnection {
    pub(in crate::renderer_process::child) fn send_database_command(
        &mut self,
        command: DatabaseCommand,
    ) -> Result<(), String> {
        command.validate().map_err(|error| error.to_string())?;
        self.writer
            .send_renderer(&RendererMessage::DatabaseCommand(command))
            .map_err(|error| error.to_string())
    }

    pub(super) fn deliver_database_event(&mut self, event: DatabaseEvent) -> Result<(), String> {
        event.validate().map_err(|error| error.to_string())?;
        let Some(mut runtime) = self.take_document(event.document) else {
            return Ok(());
        };
        if DocumentRuntime::is_worker_database_request(event.request_id) {
            // Unknown high-bit IDs are stale worker results, never page callbacks.
            let result = runtime.deliver_worker_database_event(event, self);
            self.keep_document(runtime);
            return result;
        }
        self.deliver_to(runtime, |runtime, connection| {
            runtime.deliver_database_event(event, connection)
        })
    }
}
