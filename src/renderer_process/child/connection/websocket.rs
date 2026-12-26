//! Document-scoped socket IPC and guarded delivery into the retained realm.

use super::*;
use crate::renderer_protocol::{WebSocketCommand, WebSocketEvent};

impl ChildConnection {
    pub(in crate::renderer_process::child) fn send_websocket_command(
        &mut self,
        command: WebSocketCommand,
    ) -> Result<(), String> {
        command.validate().map_err(|error| error.to_string())?;
        self.writer
            .send_renderer(&RendererMessage::WebSocketCommand(command))
            .map_err(|error| error.to_string())
    }

    pub(super) fn deliver_websocket_event(&mut self, event: WebSocketEvent) -> Result<(), String> {
        event.validate().map_err(|error| error.to_string())?;
        let Some(mut runtime) = self.take_document(event.document) else {
            return Ok(());
        };
        if DocumentRuntime::is_worker_websocket(event.socket_id) {
            // Unknown high-bit IDs are retired worker sockets, never page sockets.
            let result = runtime.deliver_worker_websocket_event(event, self);
            self.keep_document(runtime);
            return result;
        }
        self.deliver_to(runtime, |runtime, connection| {
            runtime.deliver_websocket_event(event, connection)
        })
    }
}
