//! Document-scoped commands exposed by a renderer session.

use super::*;
use crate::renderer_protocol::{
    CookieStateSnapshot, DocumentInput, DocumentStart, DocumentState, FullscreenResponse,
    PresentationAcknowledgement, PresentedViewport,
};
use crate::storage::{StorageAreaKind, StorageAreaSnapshot};

impl RendererSession {
    pub fn try_send_broadcast_delivery(
        &self,
        delivery: crate::renderer_protocol::BroadcastDelivery,
    ) -> Result<bool, String> {
        delivery.validate().map_err(|error| error.to_string())?;
        self.command_depth.begin_enqueue();
        let result = match self
            .commands
            .try_send(worker::BrokerCommand::BroadcastDelivery(delivery))
        {
            Ok(()) => Ok(true),
            Err(mpsc::TrySendError::Full(_)) => Ok(false),
            Err(mpsc::TrySendError::Disconnected(_)) => Err(self.disconnected_error()),
        };
        if !matches!(result, Ok(true)) {
            self.command_depth.finish_dequeue();
        }
        self.wake.notify();
        result
    }
    pub fn try_synchronize_storage(
        &self,
        document: DocumentId,
        update: crate::storage::StorageUpdate,
    ) -> Result<bool, String> {
        let result = self
            .state_updates
            .try_send_sync(crate::renderer_protocol::StorageSync { document, update });
        self.wake.notify();
        result
    }
    fn disconnected_error(&self) -> String {
        // Input may beat the UI's exit-event drain. The broker publishes its terminal
        // snapshot before dropping command receivers; preserve that authoritative cause.
        self.snapshot()
            .exit
            .and_then(|exit| exit.crash_surface())
            .map_or_else(
                || "renderer broker has exited".into(),
                |surface| format!("renderer broker has exited: {}", surface.detail),
            )
    }

    pub(super) fn send_command(&self, command: worker::BrokerCommand) -> Result<(), String> {
        self.command_depth.begin_enqueue();
        let result = self
            .commands
            .try_send(command)
            .map_err(|error| match error {
                mpsc::TrySendError::Full(_) => "renderer command queue is full".to_string(),
                mpsc::TrySendError::Disconnected(_) => self.disconnected_error(),
            });
        if result.is_err() {
            self.command_depth.finish_dequeue();
        }
        self.wake.notify();
        result
    }

    pub(super) fn send_blocking_command(
        &self,
        command: worker::BrokerCommand,
    ) -> Result<(), String> {
        self.wake.notify();
        self.command_depth.begin_enqueue();
        let result = self
            .commands
            .send(command)
            .map_err(|_| self.disconnected_error());
        if result.is_err() {
            self.command_depth.finish_dequeue();
        }
        self.wake.notify();
        result
    }

    fn send_lifecycle_command(&self, command: worker::LifecycleCommand) -> Result<(), String> {
        let result = self
            .lifecycle
            .send(command)
            .map_err(|_| self.disconnected_error());
        self.wake.notify();
        result
    }

    pub fn load_document(
        &self,
        start: DocumentStart,
        state: DocumentState,
        body: Vec<u8>,
    ) -> Result<(), String> {
        self.send_lifecycle_command(worker::LifecycleCommand::Buffered {
            start: Box::new(start),
            state,
            body,
        })
    }

    pub fn fetch_response_sink(&self, document: DocumentId) -> FetchResponseSink {
        FetchResponseSink::new(
            document,
            self.fetch_responses.clone(),
            self.priority_stream.clone(),
            self.wake.clone(),
            Arc::clone(&self.fetch_flow),
        )
    }

    pub fn websocket_event_sink(&self, document: DocumentId) -> WebSocketEventSink {
        WebSocketEventSink::new(document, self.fetch_stream.clone(), self.wake.clone())
    }

    pub fn database_event_sink(&self, document: DocumentId) -> DatabaseEventSink {
        DatabaseEventSink::new(
            document,
            self.database_events.clone(),
            Arc::clone(&self.database_queued_bytes),
            Arc::clone(&self.database_overflow),
            self.wake.clone(),
        )
    }

    pub fn speech_update_sink(&self, document: DocumentId) -> SpeechUpdateSink {
        SpeechUpdateSink::new(document, self.fetch_stream.clone(), self.wake.clone())
    }

    pub fn notification_update_sink(&self, document: DocumentId) -> super::NotificationUpdateSink {
        super::NotificationUpdateSink::new(
            document,
            self.fetch_stream.clone(),
            self.notification_updates.clone(),
            Arc::clone(&self.notification_overflow),
            self.wake.clone(),
        )
    }

    pub fn permission_update_sink(&self, document: DocumentId) -> super::PermissionUpdateSink {
        super::PermissionUpdateSink::new(
            document,
            self.permission_updates.clone(),
            Arc::clone(&self.permission_overflow),
            self.wake.clone(),
        )
    }

    pub fn geolocation_update_sink(&self, document: DocumentId) -> super::GeolocationUpdateSink {
        super::GeolocationUpdateSink::new(
            document,
            self.geolocation_updates.clone(),
            Arc::clone(&self.geolocation_overflow),
            self.wake.clone(),
        )
    }

    pub fn media_device_update_sink(&self, document: DocumentId) -> super::MediaDeviceUpdateSink {
        super::MediaDeviceUpdateSink::new(
            document,
            self.media_device_updates.clone(),
            Arc::clone(&self.media_device_overflow),
            self.wake.clone(),
        )
    }

    pub fn media_capture_sink(&self, document: DocumentId) -> super::MediaCaptureSink {
        super::MediaCaptureSink::new(
            document,
            self.media_capture_updates.clone(),
            Arc::clone(&self.media_capture_overflow),
            Arc::clone(&self.media_capture_frames),
            self.wake.clone(),
        )
    }

    pub fn sensor_update_sink(&self, document: DocumentId) -> super::SensorUpdateSink {
        super::SensorUpdateSink::new(
            document,
            self.sensor_updates.clone(),
            Arc::clone(&self.sensor_overflow),
            self.wake.clone(),
        )
    }

    pub fn clipboard_update_sink(&self, document: DocumentId) -> super::ClipboardUpdateSink {
        super::ClipboardUpdateSink::new(
            document,
            self.clipboard_updates.clone(),
            Arc::clone(&self.clipboard_overflow),
            self.wake.clone(),
        )
    }

    pub fn device_update_sink(&self, document: DocumentId) -> super::DeviceUpdateSink {
        super::DeviceUpdateSink::new(document, self.device_updates.clone(), self.wake.clone())
    }

    pub fn credential_update_sink(&self, document: DocumentId) -> super::CredentialUpdateSink {
        super::CredentialUpdateSink::new(
            document,
            self.credential_updates.clone(),
            Arc::clone(&self.credential_overflow),
            self.wake.clone(),
        )
    }

    pub fn worker_service_sink(&self, document: DocumentId) -> super::WorkerServiceSink {
        super::WorkerServiceSink::new(
            document,
            self.worker_service_updates.clone(),
            self.wake.clone(),
        )
    }

    pub fn peer_socket_sink(&self, document: DocumentId) -> super::PeerSocketSink {
        super::PeerSocketSink::new(
            document,
            self.peer_socket_updates.clone(),
            self.wake.clone(),
        )
    }

    pub fn file_picker_update_sink(&self, document: DocumentId) -> super::FilePickerUpdateSink {
        super::FilePickerUpdateSink::new(
            document,
            self.file_picker_updates.clone(),
            Arc::clone(&self.file_picker_overflow),
            self.wake.clone(),
        )
    }

    pub fn load_streaming_document(
        &self,
        start: DocumentStart,
        state: DocumentState,
        body: NavigationBody,
    ) -> Result<(), String> {
        body.subscribe(self.wake.clone());
        self.send_lifecycle_command(worker::LifecycleCommand::Streaming {
            start: Box::new(start),
            state,
            body,
        })
    }

    pub fn update_cookie_snapshot(&self, snapshot: CookieStateSnapshot) -> Result<(), String> {
        let result = self.state_updates.send_cookie(snapshot);
        self.wake.notify();
        result
    }

    pub fn update_storage_snapshot(
        &self,
        document: DocumentId,
        area: StorageAreaKind,
        snapshot: StorageAreaSnapshot,
    ) -> Result<(), String> {
        let result = self.state_updates.send_storage(document, area, snapshot);
        self.wake.notify();
        result
    }

    pub fn advance_time(
        &self,
        document: DocumentId,
        elapsed: Duration,
        max_callbacks: u32,
    ) -> Result<(), String> {
        let result = self.clock.send(clock::Advance {
            document,
            elapsed,
            max_callbacks,
        });
        self.wake.notify();
        result
    }

    pub fn update_viewport(
        &self,
        document: DocumentId,
        viewport: PresentedViewport,
    ) -> Result<(), String> {
        let viewport = viewport.validate().map_err(|error| error.to_string())?;
        let result = self
            .viewport
            .send(super::viewport::Update { document, viewport });
        self.wake.notify();
        result
    }

    pub fn send_input(&self, input: DocumentInput) -> Result<(), String> {
        let coalescible = input.coalescible();
        match self.try_send_input(input)? {
            true => Ok(()),
            false if coalescible => Ok(()),
            false => Err("renderer command queue is full".into()),
        }
    }

    /// Lets this renderer's documents build semantic trees; see `BrowserMessage::AccessibilityPolicy`.
    pub fn set_accessibility_policy(&self, enabled: bool) -> Result<(), String> {
        self.send_command(worker::BrokerCommand::AccessibilityPolicy(enabled))
    }

    pub fn set_gpu_canvas_policy(&self, document: DocumentId, enabled: bool) -> Result<(), String> {
        self.send_command(worker::BrokerCommand::GpuCanvasPolicy { document, enabled })
    }

    pub fn respond_fullscreen(&self, response: FullscreenResponse) -> Result<(), String> {
        response.validate().map_err(|error| error.to_string())?;
        self.send_command(worker::BrokerCommand::FullscreenResponse(response))
    }

    pub fn update_wake_lock(
        &self,
        update: crate::renderer_protocol::WakeLockUpdate,
    ) -> Result<(), String> {
        update.validate().map_err(|error| error.to_string())?;
        self.send_command(worker::BrokerCommand::WakeLockUpdate(update))
    }

    pub fn respond_pointer_lock(
        &self,
        response: crate::renderer_protocol::PointerLockResponse,
    ) -> Result<(), String> {
        response.validate().map_err(|error| error.to_string())?;
        self.send_command(worker::BrokerCommand::PointerLockResponse(response))
    }

    /// Attempts one validated input enqueue without treating backpressure as a renderer failure.
    pub fn try_send_input(&self, input: DocumentInput) -> Result<bool, String> {
        self.try_send_input_retained(input)
            .map(|pending| pending.is_none())
    }

    /// Returns the original validated input when the bounded broker channel is temporarily full.
    /// Browser UI callers use this to retain exact discrete-event ordering without blocking.
    pub fn try_send_input_retained(
        &self,
        input: DocumentInput,
    ) -> Result<Option<DocumentInput>, String> {
        input.validate().map_err(|error| error.to_string())?;
        self.command_depth.begin_enqueue();
        let result = match self.commands.try_send(worker::BrokerCommand::Input(input)) {
            Ok(()) => Ok(None),
            Err(mpsc::TrySendError::Full(worker::BrokerCommand::Input(input))) => {
                self.command_depth.finish_dequeue();
                Ok(Some(input))
            }
            Err(mpsc::TrySendError::Full(_)) => unreachable!("only input commands are sent here"),
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.command_depth.finish_dequeue();
                Err(self.disconnected_error())
            }
        };
        self.wake.notify();
        result
    }

    pub fn acknowledge_presentation(
        &self,
        acknowledgement: PresentationAcknowledgement,
    ) -> Result<(), String> {
        acknowledgement
            .validate()
            .map_err(|error| error.to_string())?;
        let result = self.acknowledgements.send(acknowledgement);
        self.wake.notify();
        result
    }

    pub fn cancel_document(&self, document: DocumentId) -> Result<(), String> {
        self.send_lifecycle_command(worker::LifecycleCommand::Cancel(document))
    }
}
