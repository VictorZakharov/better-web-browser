//! Requests a page makes of browser services. All but broadcasts are checked before their
//! document is, so a malformed request is an error even from a replaced document.

use super::*;

impl Broker {
    pub(super) fn process_service_message(
        &mut self,
        message: RendererMessage,
    ) -> Result<(), ProtocolError> {
        match message {
            RendererMessage::BroadcastCommand(command) => self.emit_current(
                command.document,
                command.validate(),
                RendererEvent::BroadcastCommand(command),
            ),
            RendererMessage::WebSocketCommand(command) => self.emit_validated(
                command.validate(),
                command.document,
                RendererEvent::WebSocketCommand(command),
            ),
            RendererMessage::DatabaseCommand(command) => self.emit_validated(
                command.validate(),
                command.document,
                RendererEvent::DatabaseCommand(command),
            ),
            RendererMessage::WorkerServiceRequest(request) => self.emit_validated(
                request.validate(),
                request.document,
                RendererEvent::WorkerServiceRequest(request),
            ),
            RendererMessage::PeerSocketCommand(command) => self.emit_validated(
                command.validate(),
                command.document,
                RendererEvent::PeerSocketCommand(command),
            ),
            RendererMessage::SpeechRequest(_)
            | RendererMessage::GeolocationRequest(_)
            | RendererMessage::MediaDeviceRequest(_)
            | RendererMessage::MediaCaptureRequest(_)
            | RendererMessage::SensorRequest(_) => self.process_media_request(message),
            _ => self.process_prompt_request(message),
        }
    }

    fn process_media_request(&mut self, message: RendererMessage) -> Result<(), ProtocolError> {
        match message {
            RendererMessage::SpeechRequest(request) => self.emit_validated(
                request.validate(),
                request.document,
                RendererEvent::SpeechRequest(request),
            ),
            RendererMessage::GeolocationRequest(request) => self.emit_validated(
                request.validate(),
                request.document,
                RendererEvent::GeolocationRequest(request),
            ),
            RendererMessage::MediaDeviceRequest(request) => self.emit_validated(
                request.validate(),
                request.document,
                RendererEvent::MediaDeviceRequest(request),
            ),
            RendererMessage::MediaCaptureRequest(request) => self.emit_validated(
                request.validate(),
                request.document,
                RendererEvent::MediaCaptureRequest(request),
            ),
            RendererMessage::SensorRequest(request) => self.emit_validated(
                request.validate(),
                request.document,
                RendererEvent::SensorRequest(request),
            ),
            _ => Err(ProtocolError::InvalidPayload("renderer document message")),
        }
    }

    fn process_prompt_request(&mut self, message: RendererMessage) -> Result<(), ProtocolError> {
        match message {
            RendererMessage::NotificationRequest(request) => self.emit_validated(
                request.validate(),
                request.document,
                RendererEvent::NotificationRequest(request),
            ),
            RendererMessage::ProtocolHandlerRequest(request) => self.emit_validated(
                request.validate(),
                request.document,
                RendererEvent::ProtocolHandlerRequest(request),
            ),
            RendererMessage::PermissionRequest(request) => self.emit_validated(
                request.validate(),
                request.document,
                RendererEvent::PermissionRequest(request),
            ),
            RendererMessage::ClipboardRequest(request) => self.emit_validated(
                request.validate(),
                request.document,
                RendererEvent::ClipboardRequest(request),
            ),
            RendererMessage::CredentialRequest(request) => self.emit_validated(
                request.validate(),
                request.document,
                RendererEvent::CredentialRequest(request),
            ),
            RendererMessage::DeviceRequest(request) => self.emit_validated(
                request.validate(),
                request.document,
                RendererEvent::DeviceRequest(request),
            ),
            RendererMessage::FilePickerRequest(request) => self.emit_validated(
                request.validate(),
                request.document,
                RendererEvent::FilePickerRequest(request),
            ),
            _ => Err(ProtocolError::InvalidPayload("renderer document message")),
        }
    }

    fn emit_validated(
        &mut self,
        valid: Result<(), ProtocolError>,
        document: DocumentId,
        event: RendererEvent,
    ) -> Result<(), ProtocolError> {
        valid?;
        self.emit_active(document, event)
    }
}
