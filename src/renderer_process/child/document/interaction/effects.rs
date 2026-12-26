//! Admission of what scripts asked for while they handled an input or a scheduler turn.
use super::*;

impl DocumentRuntime {
    pub(in crate::renderer_process::child::document) fn admit_user_input_outcome(
        &mut self,
        outcome: &mut ScriptOutcome,
        connection: &mut ChildConnection,
    ) -> Result<(), String> {
        // Media acknowledgements can run callbacks that produce more side effects.
        self.collect_document_stream_changes();
        // Collect those after the bounded media-action drain, not before it.
        self.apply_media_actions(outcome, connection)?;
        self.apply_graph_audio_actions(outcome, connection)?;
        self.apply_font_actions(outcome);
        self.queue_script_requests(outcome);
        self.pending_worker_actions
            .append(&mut outcome.worker_actions);
        self.start_file_picker_requests(outcome, connection)?;
        connection.send_network_state_updates(self.id, outcome)?;
        self.start_pending_survivable_fetches(connection)?;
        self.start_pending_requests(connection)?;
        connection.send_state_mutations(self.id, self.last_input_sequence, outcome)
    }

    pub(in crate::renderer_process::child::document) fn queue_script_requests(
        &mut self,
        outcome: &mut ScriptOutcome,
    ) {
        self.pending_fetches.append(&mut outcome.fetch_actions);
        self.pending_websockets
            .append(&mut outcome.websocket_actions);
        self.pending_databases.append(&mut outcome.database_actions);
        self.pending_speech_requests
            .append(&mut outcome.speech_actions);
        self.pending_notification_requests
            .append(&mut outcome.notification_actions);
        self.pending_protocol_handler_requests
            .append(&mut outcome.protocol_handler_actions);
        self.pending_permission_requests
            .append(&mut outcome.permission_actions);
        self.pending_geolocation_requests
            .append(&mut outcome.geolocation_actions);
        self.pending_media_device_requests
            .append(&mut outcome.media_device_actions);
        self.pending_sensor_requests
            .append(&mut outcome.sensor_actions);
        self.pending_clipboard_requests
            .append(&mut outcome.clipboard_actions);
        self.pending_credential_requests
            .append(&mut outcome.credential_actions);
        self.pending_device_requests
            .append(&mut outcome.device_actions);
    }

    pub(in crate::renderer_process::child::document) fn start_pending_requests(
        &mut self,
        connection: &mut ChildConnection,
    ) -> Result<(), String> {
        self.start_pending_speech_requests(connection)?;
        self.start_pending_notification_requests(connection)?;
        self.start_pending_protocol_handler_requests(connection)?;
        self.start_pending_permission_requests(connection)?;
        self.start_pending_geolocation_requests(connection)?;
        self.start_pending_media_device_requests(connection)?;
        self.start_pending_sensor_requests(connection)?;
        self.start_pending_clipboard_requests(connection)?;
        self.start_pending_credential_requests(connection)?;
        self.start_pending_device_requests(connection)
    }
}
