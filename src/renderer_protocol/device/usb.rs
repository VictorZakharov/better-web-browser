//! What a document asks of a USB device, and what it learns about one.

use super::{Base64Bytes, MAX_DEVICE_TRANSFER_BYTES, MAX_FILTERS, text_is_bounded};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum UsbAction {
    /// The connected devices that this origin may already use.
    Devices,
    /// Lets the user choose a device.
    RequestDevice {
        filters: Vec<UsbFilter>,
        exclusions: Vec<UsbFilter>,
    },
    Forget {
        device: u64,
    },
    Open {
        device: u64,
    },
    Close {
        device: u64,
    },
    Reset {
        device: u64,
    },
    SelectConfiguration {
        device: u64,
        value: u8,
    },
    Claim {
        device: u64,
        interface: u8,
    },
    Release {
        device: u64,
        interface: u8,
    },
    SelectAlternate {
        device: u64,
        interface: u8,
        setting: u8,
    },
    ControlIn {
        device: u64,
        setup: UsbSetup,
        length: u16,
    },
    ControlOut {
        device: u64,
        setup: UsbSetup,
        data: Base64Bytes,
    },
    /// Endpoints are named by their number alone, without the bit for the direction.
    TransferIn {
        device: u64,
        endpoint: u8,
        length: u32,
    },
    TransferOut {
        device: u64,
        endpoint: u8,
        data: Base64Bytes,
    },
    ClearHalt {
        device: u64,
        endpoint: u8,
        input: bool,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UsbFilter {
    pub vendor_id: Option<u16>,
    pub product_id: Option<u16>,
    pub class_code: Option<u8>,
    pub subclass_code: Option<u8>,
    pub protocol_code: Option<u8>,
    pub serial_number: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UsbSetup {
    pub request_type: UsbRequestType,
    pub recipient: UsbRecipient,
    pub request: u8,
    pub value: u16,
    pub index: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UsbRequestType {
    Standard,
    Class,
    Vendor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UsbRecipient {
    Device,
    Interface,
    Endpoint,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UsbStatus {
    Ok,
    Stall,
    Babble,
}

/// A device with everything that its descriptors say. Versions are the binary-coded numbers of the
/// device descriptor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UsbDeviceInfo {
    pub handle: u64,
    pub usb_version: u16,
    pub device_version: u16,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    pub vendor_id: u16,
    pub product_id: u16,
    pub manufacturer_name: Option<String>,
    pub product_name: Option<String>,
    pub serial_number: Option<String>,
    /// The value of the configuration in use, if the device has one.
    pub active: Option<u8>,
    pub configurations: Vec<UsbConfiguration>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UsbConfiguration {
    pub value: u8,
    pub name: Option<String>,
    pub interfaces: Vec<UsbInterface>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UsbInterface {
    pub number: u8,
    pub alternates: Vec<UsbAlternate>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UsbAlternate {
    pub setting: u8,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    pub name: Option<String>,
    pub endpoints: Vec<UsbEndpoint>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UsbEndpoint {
    pub number: u8,
    pub input: bool,
    pub kind: UsbEndpointKind,
    pub packet_size: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UsbEndpointKind {
    Bulk,
    Interrupt,
    Isochronous,
}

impl UsbAction {
    pub fn device(&self) -> Option<u64> {
        match self {
            Self::Devices | Self::RequestDevice { .. } => None,
            Self::Forget { device }
            | Self::Open { device }
            | Self::Close { device }
            | Self::Reset { device }
            | Self::SelectConfiguration { device, .. }
            | Self::Claim { device, .. }
            | Self::Release { device, .. }
            | Self::SelectAlternate { device, .. }
            | Self::ControlIn { device, .. }
            | Self::ControlOut { device, .. }
            | Self::TransferIn { device, .. }
            | Self::TransferOut { device, .. }
            | Self::ClearHalt { device, .. } => Some(*device),
        }
    }

    pub(super) fn is_bounded(&self) -> bool {
        match self {
            Self::RequestDevice {
                filters,
                exclusions,
            } => {
                filters.len() <= MAX_FILTERS
                    && exclusions.len() <= MAX_FILTERS
                    && filters.iter().chain(exclusions).all(UsbFilter::is_valid)
            }
            Self::ControlOut { data, .. } => data.0.len() <= usize::from(u16::MAX),
            Self::TransferIn {
                endpoint, length, ..
            } => is_endpoint(*endpoint) && *length as usize <= MAX_DEVICE_TRANSFER_BYTES,
            Self::TransferOut { endpoint, data, .. } => {
                is_endpoint(*endpoint) && data.0.len() <= MAX_DEVICE_TRANSFER_BYTES
            }
            Self::ClearHalt { endpoint, .. } => is_endpoint(*endpoint),
            _ => true,
        }
    }
}

fn is_endpoint(number: u8) -> bool {
    (1..=15).contains(&number)
}

impl UsbFilter {
    /// A narrower member means nothing without the wider one.
    /// https://wicg.github.io/webusb/#dfn-valid-filter
    fn is_valid(&self) -> bool {
        (self.product_id.is_none() || self.vendor_id.is_some())
            && (self.subclass_code.is_none() || self.class_code.is_some())
            && (self.protocol_code.is_none() || self.subclass_code.is_some())
            && text_is_bounded(&self.serial_number)
    }
}
