//! Features that need the user or a grant: notifications, clipboard, files, credentials, devices.

use super::super::{
    clipboard, credential, device, file_picker, notification, permission, protocol_handler,
    wake_lock,
};
use super::frame;
use crate::renderer_protocol::{BrowserMessage, ProtocolError, RendererMessage};

pub(in super::super) fn encode_browser(
    message: &BrowserMessage,
) -> Result<(u16, Vec<u8>), ProtocolError> {
    match message {
        BrowserMessage::NotificationUpdate(update) => {
            frame(0x01a1, notification::encode_update(update))
        }
        BrowserMessage::ClipboardUpdate(update) => frame(0x01f1, clipboard::encode_update(update)),
        BrowserMessage::WakeLockUpdate(update) => frame(0x0211, wake_lock::encode_update(update)),
        BrowserMessage::PermissionUpdate(update) => {
            frame(0x0221, permission::encode_update(update))
        }
        BrowserMessage::FilePickerUpdate(update) => {
            frame(0x0241, file_picker::encode_update(update))
        }
        BrowserMessage::CredentialUpdate(update) => {
            frame(0x0261, credential::encode_update(update))
        }
        BrowserMessage::DeviceUpdate(update) => frame(0x0291, device::encode_update(update)),
        _ => Err(ProtocolError::InvalidPayload("browser service message")),
    }
}

pub(in super::super) fn decode_browser(
    kind: u16,
    payload: &[u8],
) -> Result<BrowserMessage, ProtocolError> {
    match kind {
        0x01a1 => notification::decode_update(payload).map(BrowserMessage::NotificationUpdate),
        0x01f1 => clipboard::decode_update(payload).map(BrowserMessage::ClipboardUpdate),
        0x0211 => wake_lock::decode_update(payload).map(BrowserMessage::WakeLockUpdate),
        0x0221 => permission::decode_update(payload).map(BrowserMessage::PermissionUpdate),
        0x0241 => file_picker::decode_update(payload).map(BrowserMessage::FilePickerUpdate),
        0x0261 => credential::decode_update(payload).map(BrowserMessage::CredentialUpdate),
        0x0291 => device::decode_update(payload).map(BrowserMessage::DeviceUpdate),
        _ => Err(ProtocolError::UnexpectedMessage(kind)),
    }
}

pub(in super::super) fn encode_renderer(
    message: &RendererMessage,
) -> Result<(u16, Vec<u8>), ProtocolError> {
    match message {
        RendererMessage::NotificationRequest(request) => {
            frame(0x01a0, notification::encode_request(request))
        }
        RendererMessage::ProtocolHandlerRequest(request) => {
            frame(0x01e0, protocol_handler::encode_request(request))
        }
        RendererMessage::ClipboardRequest(request) => {
            frame(0x01f0, clipboard::encode_request(request))
        }
        RendererMessage::WakeLockRequest(request) => {
            frame(0x0210, wake_lock::encode_request(request))
        }
        RendererMessage::PermissionRequest(request) => {
            frame(0x0220, permission::encode_request(request))
        }
        RendererMessage::FilePickerRequest(request) => {
            frame(0x0240, file_picker::encode_request(request))
        }
        RendererMessage::CredentialRequest(request) => {
            frame(0x0260, credential::encode_request(request))
        }
        RendererMessage::DeviceRequest(request) => frame(0x0290, device::encode_request(request)),
        _ => Err(ProtocolError::InvalidPayload("renderer service message")),
    }
}

pub(in super::super) fn decode_renderer(
    kind: u16,
    payload: &[u8],
) -> Result<RendererMessage, ProtocolError> {
    match kind {
        0x01a0 => notification::decode_request(payload).map(RendererMessage::NotificationRequest),
        0x01e0 => {
            protocol_handler::decode_request(payload).map(RendererMessage::ProtocolHandlerRequest)
        }
        0x01f0 => clipboard::decode_request(payload).map(RendererMessage::ClipboardRequest),
        0x0210 => wake_lock::decode_request(payload).map(RendererMessage::WakeLockRequest),
        0x0220 => permission::decode_request(payload).map(RendererMessage::PermissionRequest),
        0x0240 => file_picker::decode_request(payload).map(RendererMessage::FilePickerRequest),
        0x0260 => credential::decode_request(payload).map(RendererMessage::CredentialRequest),
        0x0290 => device::decode_request(payload).map(RendererMessage::DeviceRequest),
        _ => Err(ProtocolError::UnexpectedMessage(kind)),
    }
}
