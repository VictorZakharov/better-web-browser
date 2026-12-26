//! Web Bluetooth, WebUSB and speech recognition requests. A document names a device only by a number that the browser
//! gave its origin after the user had chosen the device; the browser owns every connection.
//! https://webbluetoothcg.github.io/web-bluetooth/ and https://wicg.github.io/webusb/

mod bluetooth;
mod speech;
mod usb;

pub use bluetooth::{
    BluetoothAction, BluetoothAttribute, BluetoothDeviceInfo, BluetoothFilter,
    BluetoothManufacturerFilter,
};
pub use speech::{
    MAX_SPEECH_ALTERNATIVES, RecognitionAction, RecognitionProgress, SpeechAlternative,
};
pub use usb::{
    UsbAction, UsbAlternate, UsbConfiguration, UsbDeviceInfo, UsbEndpoint, UsbEndpointKind,
    UsbFilter, UsbInterface, UsbRecipient, UsbRequestType, UsbSetup, UsbStatus,
};

use super::{Base64Bytes, DocumentId, ProtocolError};
use crate::fetch::RequestClient;
use serde::{Deserialize, Serialize};

/// The most bytes that one transfer may move.
pub const MAX_DEVICE_TRANSFER_BYTES: usize = 4 * 1024 * 1024;
/// Bounds one encoded request or reply: a whole transfer as base64 text, and its description.
pub const MAX_DEVICE_PAYLOAD_BYTES: usize = MAX_DEVICE_TRANSFER_BYTES / 3 * 4 + 64 * 1024;
const MAX_FILTERS: usize = 64;
const MAX_TEXT_BYTES: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceRequest {
    pub document: DocumentId,
    pub request_id: u64,
    pub client: RequestClient,
    pub action: DeviceAction,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "api", content = "action", rename_all = "camelCase")]
pub enum DeviceAction {
    Bluetooth(BluetoothAction),
    Usb(UsbAction),
    Speech(RecognitionAction),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceUpdate {
    pub document: DocumentId,
    /// The request that this answers, or zero for an event.
    pub request_id: u64,
    pub reply: DeviceReply,
}

/// The page's realm reads this as JSON.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DeviceReply {
    Value(DeviceValue),
    Error {
        name: DeviceErrorName,
        message: String,
    },
    Event(DeviceEvent),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum DeviceValue {
    Done,
    Available(bool),
    BluetoothDevices(Vec<BluetoothDeviceInfo>),
    Attributes(Vec<BluetoothAttribute>),
    Bytes(Base64Bytes),
    Languages(Vec<String>),
    UsbDevices(Vec<UsbDeviceInfo>),
    UsbIn {
        status: UsbStatus,
        data: Base64Bytes,
    },
    UsbOut {
        status: UsbStatus,
        written: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum DeviceEvent {
    BluetoothDisconnected {
        device: u64,
    },
    BluetoothValue {
        device: u64,
        characteristic: u64,
        value: Base64Bytes,
    },
    UsbConnected {
        device: Box<UsbDeviceInfo>,
    },
    UsbDisconnected {
        device: u64,
    },
    Speech {
        session: u64,
        progress: RecognitionProgress,
    },
}

/// The DOMException that a failed request reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceErrorName {
    #[serde(rename = "AbortError")]
    Abort,
    #[serde(rename = "InvalidAccessError")]
    InvalidAccess,
    #[serde(rename = "InvalidStateError")]
    InvalidState,
    #[serde(rename = "NetworkError")]
    Network,
    #[serde(rename = "NotAllowedError")]
    NotAllowed,
    #[serde(rename = "NotFoundError")]
    NotFound,
    #[serde(rename = "NotSupportedError")]
    NotSupported,
    #[serde(rename = "SecurityError")]
    Security,
}

impl DeviceAction {
    /// The device that the request is about, if it is about one.
    pub fn device(&self) -> Option<u64> {
        match self {
            Self::Bluetooth(action) => action.device(),
            Self::Usb(action) => action.device(),
            Self::Speech(_) => None,
        }
    }
}

impl DeviceRequest {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        let bounded = match &self.action {
            DeviceAction::Bluetooth(action) => action.is_bounded(),
            DeviceAction::Usb(action) => action.is_bounded(),
            DeviceAction::Speech(action) => action.is_bounded(),
        };
        (self.request_id != 0 && self.action.device() != Some(0) && bounded)
            .then_some(())
            .ok_or(ProtocolError::InvalidPayload("device request"))
    }
}

impl DeviceUpdate {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        (matches!(self.reply, DeviceReply::Event(_)) == (self.request_id == 0))
            .then_some(())
            .ok_or(ProtocolError::InvalidPayload("device update identifier"))
    }
}

fn text_is_bounded(text: &Option<String>) -> bool {
    text.as_ref()
        .is_none_or(|text| text.len() <= MAX_TEXT_BYTES)
}
