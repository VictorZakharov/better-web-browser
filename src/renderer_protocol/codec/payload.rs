mod broadcast_channel;
mod clipboard;
mod credential;
mod database;
mod device;
mod document;
mod fetch;
mod file_picker;
mod geolocation;
mod input;
mod media_capture;
mod media_devices;
mod notification;
mod peer_sockets;
mod permission;
mod policy;
mod protocol_handler;
mod sensor;
mod services;
mod session;
mod speech;
mod state;
mod storage_sync;
mod test_command;
mod wake_lock;
mod websocket;
mod worker_service;

use self::document::{
    decode_browser_document, decode_renderer_document, encode_browser_document,
    encode_renderer_document,
};
use self::input::{
    decode_browser_input, decode_renderer_input, encode_browser_input, encode_renderer_input,
};
use self::services::{channels, media, prompts};
use self::state::{
    decode_browser_state, decode_renderer_state, encode_browser_state, encode_renderer_state,
};
use super::ProtocolError;
use crate::renderer_protocol::video::VideoFrameChunk;
use crate::renderer_protocol::{BrowserMessage, RendererMessage};

pub(super) fn encode_browser(message: &BrowserMessage) -> Result<(u16, Vec<u8>), ProtocolError> {
    match message {
        BrowserMessage::BeginDocument(_)
        | BrowserMessage::BeginStreamingDocument(_)
        | BrowserMessage::AbortDocument { .. }
        | BrowserMessage::DocumentChunk(_)
        | BrowserMessage::EndDocument(_)
        | BrowserMessage::FetchResponseStart(_)
        | BrowserMessage::FetchResponseChunk(_)
        | BrowserMessage::FetchResponseEnd(_)
        | BrowserMessage::FetchResponseAbort(_)
        | BrowserMessage::AdvanceTime { .. }
        | BrowserMessage::ViewportChanged { .. }
        | BrowserMessage::CancelDocument(_) => encode_browser_document(message),
        BrowserMessage::Input(_)
        | BrowserMessage::PresentationAcknowledged(_)
        | BrowserMessage::FullscreenResponse(_)
        | BrowserMessage::PointerLockResponse(_) => encode_browser_input(message),
        BrowserMessage::CookieSnapshot(_)
        | BrowserMessage::StorageSnapshotStart(_)
        | BrowserMessage::StorageSnapshotEntry(_)
        | BrowserMessage::StorageSnapshotEnd(_) => encode_browser_state(message),
        BrowserMessage::SpeechUpdate(_)
        | BrowserMessage::GeolocationUpdate(_)
        | BrowserMessage::MediaDeviceUpdate(_)
        | BrowserMessage::SensorUpdate(_)
        | BrowserMessage::MediaCaptureUpdate(_)
        | BrowserMessage::MediaCaptureFrame(_) => media::encode_browser(message),
        BrowserMessage::NotificationUpdate(_)
        | BrowserMessage::ClipboardUpdate(_)
        | BrowserMessage::WakeLockUpdate(_)
        | BrowserMessage::PermissionUpdate(_)
        | BrowserMessage::FilePickerUpdate(_)
        | BrowserMessage::CredentialUpdate(_)
        | BrowserMessage::DeviceUpdate(_) => prompts::encode_browser(message),
        BrowserMessage::StorageSync(_)
        | BrowserMessage::WebSocketEvent(_)
        | BrowserMessage::DatabaseEvent(_)
        | BrowserMessage::BroadcastDelivery(_)
        | BrowserMessage::WorkerServiceUpdate(_)
        | BrowserMessage::PeerSocketUpdate(_) => channels::encode_browser(message),
        BrowserMessage::GpuCanvasPolicy { .. }
        | BrowserMessage::AccessibilityPolicy { .. }
        | BrowserMessage::Hello { .. }
        | BrowserMessage::Ping(_)
        | BrowserMessage::Shutdown
        | BrowserMessage::ProtocolFailure(_)
        | BrowserMessage::Test(_) => session::encode_browser(message),
    }
}

pub(super) fn decode_browser(kind: u16, payload: &[u8]) -> Result<BrowserMessage, ProtocolError> {
    match kind {
        0x0101 | 0x0103 | 0x0105 | 0x0107 | 0x0109 | 0x0111 | 0x0113 | 0x0115 | 0x0117 | 0x0121
        | 0x0123 | 0x0125 => decode_browser_document(kind, payload),
        0x0131 | 0x0133 | 0x0135 | 0x0137 => decode_browser_state(kind, payload),
        0x0141 | 0x0143 | 0x0145 | 0x0147 | 0x0149 | 0x014b | 0x014d | 0x014f | 0x0151 | 0x0153
        | 0x0155 | 0x0157 | 0x0159 => decode_browser_input(kind, payload),
        0x0191 | 0x01b1 | 0x01c1 | 0x01d1 | 0x0231 | 0x0233 => media::decode_browser(kind, payload),
        0x01a1 | 0x01f1 | 0x0211 | 0x0221 | 0x0241 | 0x0261 | 0x0291 => {
            prompts::decode_browser(kind, payload)
        }
        0x0138 | 0x0171 | 0x0181 | 0x0201 | 0x0271 | 0x0281 => {
            channels::decode_browser(kind, payload)
        }
        _ => session::decode_browser(kind, payload),
    }
}

pub(super) fn encode_renderer(message: &RendererMessage) -> Result<(u16, Vec<u8>), ProtocolError> {
    match message {
        RendererMessage::VideoFrame(chunk) => Ok((0x0160, chunk.encode()?)),
        RendererMessage::FetchBatchStart { .. }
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
        | RendererMessage::ScrollCompleted { .. } => encode_renderer_document(message),
        RendererMessage::FullscreenRequest(_)
        | RendererMessage::PointerLockRequest(_)
        | RendererMessage::TextSelectionUpdate(_) => encode_renderer_input(message),
        RendererMessage::CookieMutation(_)
        | RendererMessage::PolicyMutation(_)
        | RendererMessage::StorageMutation(_)
        | RendererMessage::StateSnapshotApplied(_) => encode_renderer_state(message),
        RendererMessage::SpeechRequest(_)
        | RendererMessage::GeolocationRequest(_)
        | RendererMessage::MediaDeviceRequest(_)
        | RendererMessage::SensorRequest(_)
        | RendererMessage::MediaCaptureRequest(_) => media::encode_renderer(message),
        RendererMessage::NotificationRequest(_)
        | RendererMessage::ProtocolHandlerRequest(_)
        | RendererMessage::ClipboardRequest(_)
        | RendererMessage::WakeLockRequest(_)
        | RendererMessage::PermissionRequest(_)
        | RendererMessage::FilePickerRequest(_)
        | RendererMessage::CredentialRequest(_)
        | RendererMessage::DeviceRequest(_) => prompts::encode_renderer(message),
        RendererMessage::WebSocketCommand(_)
        | RendererMessage::DatabaseCommand(_)
        | RendererMessage::BroadcastCommand(_)
        | RendererMessage::WorkerServiceRequest(_)
        | RendererMessage::PeerSocketCommand(_) => channels::encode_renderer(message),
        RendererMessage::Ready { .. }
        | RendererMessage::Pong(_)
        | RendererMessage::ShutdownComplete
        | RendererMessage::Diagnostic(_)
        | RendererMessage::Restrictions(_) => session::encode_renderer(message),
    }
}

pub(super) fn decode_renderer(kind: u16, payload: &[u8]) -> Result<RendererMessage, ProtocolError> {
    match kind {
        0x0160 => VideoFrameChunk::decode(payload).map(RendererMessage::VideoFrame),
        0x0102 | 0x0104 | 0x0106 | 0x0108 | 0x010a | 0x010c | 0x0112 | 0x0114 | 0x0116 | 0x0118
        | 0x011a | 0x011e | 0x0120 | 0x0122 => decode_renderer_document(kind, payload),
        0x0132 | 0x0134 | 0x0136 | 0x013a => decode_renderer_state(kind, payload),
        0x0150 | 0x0152 | 0x0156 => decode_renderer_input(kind, payload),
        0x0190 | 0x01b0 | 0x01c0 | 0x01d0 | 0x0230 => media::decode_renderer(kind, payload),
        0x01a0 | 0x01e0 | 0x01f0 | 0x0210 | 0x0220 | 0x0240 | 0x0260 | 0x0290 => {
            prompts::decode_renderer(kind, payload)
        }
        0x0170 | 0x0180 | 0x0200 | 0x0270 | 0x0280 => channels::decode_renderer(kind, payload),
        _ => session::decode_renderer(kind, payload),
    }
}
