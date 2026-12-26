//! Dispatch incoming renderer protocol frames without blocking producers or the UI.
use super::*;
use crate::renderer_protocol::{
    RENDERER_DIAGNOSTIC_INTERNAL_ERROR, RENDERER_DIAGNOSTIC_PROTOCOL_ERROR,
    RENDERER_DIAGNOSTIC_TASK_STAGE, RENDERER_DIAGNOSTIC_TASK_STARTED,
};

impl Broker {
    pub(super) fn process_messages(&mut self) {
        for _ in 0..crate::limits::MAX_QUEUED_RENDERER_IPC_MESSAGES {
            let Ok(message) = self.resources().incoming.try_recv() else {
                break;
            };
            self.resources().incoming_depth.finish_dequeue();
            let keep_reading = match message {
                Ok(message) => self.process_message(message),
                Err(error) => self.process_read_error(error),
            };
            if !keep_reading {
                break;
            }
        }
    }

    /// Returns whether more messages may follow.
    fn process_message(&mut self, message: RendererMessage) -> bool {
        match message {
            RendererMessage::VideoFrame(chunk) => self.process_video_chunk(chunk),
            RendererMessage::Pong(token) => self.acknowledge_task(token),
            RendererMessage::ShutdownComplete => {
                if self.shutdown_deadline.is_some() {
                    self.shutdown_acknowledged = true;
                } else {
                    self.protocol_failure("unsolicited renderer shutdown completion".into());
                }
            }
            RendererMessage::Diagnostic(diagnostic) => {
                return self.process_diagnostic(diagnostic.code, diagnostic.text);
            }
            RendererMessage::Restrictions(report) => {
                if let Some(reply) = self.pending_probe.take() {
                    let _ = reply.send(Ok(report));
                } else {
                    self.protocol_failure("unsolicited renderer restriction report".into());
                }
            }
            message @ (RendererMessage::FetchBatchStart { .. }
            | RendererMessage::FetchRequestStart { .. }
            | RendererMessage::FetchRequestChunk(_)
            | RendererMessage::FetchRequestEnd(_)
            | RendererMessage::FetchRequestAbort { .. }
            | RendererMessage::FetchResponseConsumed { .. }
            | RendererMessage::PresentationStart { .. }
            | RendererMessage::PresentationChunk(_)
            | RendererMessage::PresentationEnd { .. }
            | RendererMessage::RuntimeUpdate(_)
            | RendererMessage::DocumentFailed { .. }
            | RendererMessage::NavigationRequested { .. }
            | RendererMessage::PointerCursor(_)
            | RendererMessage::ScrollCompleted { .. }
            | RendererMessage::TextSelectionUpdate(_)
            | RendererMessage::FullscreenRequest(_)
            | RendererMessage::PointerLockRequest(_)
            | RendererMessage::WakeLockRequest(_)
            | RendererMessage::CookieMutation(_)
            | RendererMessage::PolicyMutation(_)
            | RendererMessage::StorageMutation(_)
            | RendererMessage::BroadcastCommand(_)
            | RendererMessage::WebSocketCommand(_)
            | RendererMessage::DatabaseCommand(_)
            | RendererMessage::SpeechRequest(_)
            | RendererMessage::NotificationRequest(_)
            | RendererMessage::ProtocolHandlerRequest(_)
            | RendererMessage::PermissionRequest(_)
            | RendererMessage::GeolocationRequest(_)
            | RendererMessage::MediaDeviceRequest(_)
            | RendererMessage::MediaCaptureRequest(_)
            | RendererMessage::SensorRequest(_)
            | RendererMessage::ClipboardRequest(_)
            | RendererMessage::CredentialRequest(_)
            | RendererMessage::DeviceRequest(_)
            | RendererMessage::WorkerServiceRequest(_)
            | RendererMessage::PeerSocketCommand(_)
            | RendererMessage::FilePickerRequest(_)
            | RendererMessage::StateSnapshotApplied(_)) => {
                if let Err(error) = self.process_document_message(message) {
                    self.protocol_failure(error.to_string());
                }
            }
            RendererMessage::Ready { .. } => {
                self.protocol_failure("duplicate renderer Ready".into());
            }
        }
        true
    }

    fn process_read_error(&mut self, error: ProtocolError) -> bool {
        if self.shutdown_acknowledged {
            return false;
        }
        let failure = match error {
            ProtocolError::Io(error) => {
                if wait_for_process(&self.resources().process, Duration::from_millis(100)) {
                    return false;
                }
                format!("renderer IPC closed unexpectedly: {error}")
            }
            error => error.to_string(),
        };
        self.protocol_failure(failure);
        true
    }

    fn acknowledge_task(&mut self, token: u64) {
        // Token zero acknowledges completed work or independently bounded progress.
        // Real Ping tokens start at one and retain reply routing.
        {
            let mut shared = self.shared();
            shared.last_pong = Instant::now();
            shared.state = RendererState::Running;
            shared.active_task = None;
            shared.active_task_started = None;
        }
        if token != 0
            && let Some(reply) = self.pending_pings.remove(&token)
        {
            let _ = reply.send(Ok(()));
        }
    }

    fn process_diagnostic(&mut self, code: u16, text: String) -> bool {
        if code == RENDERER_DIAGNOSTIC_TASK_STARTED {
            let mut shared = self.shared();
            shared.last_pong = Instant::now();
            shared.state = RendererState::Running;
            shared.active_task = Some(text);
            shared.active_task_started = Some(Instant::now());
            return true;
        }
        if code == RENDERER_DIAGNOSTIC_TASK_STAGE {
            self.shared().active_task = Some(text);
            return true;
        }
        if self.exit_reason.is_none() {
            self.exit_reason = match code {
                RENDERER_DIAGNOSTIC_INTERNAL_ERROR => {
                    Some(RendererExitReason::InternalFailure(text.clone()))
                }
                RENDERER_DIAGNOSTIC_PROTOCOL_ERROR => {
                    Some(RendererExitReason::ProtocolFailure(text.clone()))
                }
                _ => None,
            };
        }
        if let Err(error) = self.emit_event(RendererEvent::Diagnostic { code, text }) {
            self.protocol_failure(error.to_string());
            return false;
        }
        true
    }
}
