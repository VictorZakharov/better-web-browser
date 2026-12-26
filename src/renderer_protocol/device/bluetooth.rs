//! What a document asks of a Bluetooth Low Energy device, and what it learns about one.

use super::{Base64Bytes, MAX_FILTERS, MAX_TEXT_BYTES, text_is_bounded};
use serde::{Deserialize, Serialize};

const MAX_UUID_BYTES: usize = 36;
const MAX_LISTED_UUIDS: usize = 256;
/// The longest value of a GATT attribute.
/// https://webbluetoothcg.github.io/web-bluetooth/#dom-bluetoothremotegattcharacteristic-writevalue
const MAX_ATTRIBUTE_BYTES: usize = 512;

/// UUIDs are lower-case text of 36 characters. Services, characteristics and descriptors are named
/// by numbers that the browser gave out; they end with their connection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum BluetoothAction {
    Availability,
    /// The devices that this origin may already use.
    Devices,
    /// Lets the user choose a device.
    RequestDevice {
        filters: Vec<BluetoothFilter>,
        exclusions: Vec<BluetoothFilter>,
        accept_all: bool,
        optional_services: Vec<String>,
    },
    Forget {
        device: u64,
    },
    Connect {
        device: u64,
    },
    Disconnect {
        device: u64,
    },
    Services {
        device: u64,
        uuid: Option<String>,
    },
    Characteristics {
        device: u64,
        service: u64,
        uuid: Option<String>,
    },
    Descriptors {
        device: u64,
        characteristic: u64,
        uuid: Option<String>,
    },
    /// Reads a characteristic or a descriptor.
    Read {
        device: u64,
        attribute: u64,
    },
    /// Writes a characteristic or a descriptor.
    Write {
        device: u64,
        attribute: u64,
        value: Base64Bytes,
        /// Whether the device has to confirm the write. The browser decides when this is absent.
        response: Option<bool>,
    },
    Notifications {
        device: u64,
        characteristic: u64,
        on: bool,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BluetoothFilter {
    pub services: Vec<String>,
    pub name: Option<String>,
    pub name_prefix: Option<String>,
    pub manufacturers: Vec<BluetoothManufacturerFilter>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BluetoothManufacturerFilter {
    pub company: u16,
    pub prefix: Base64Bytes,
    /// As long as the prefix.
    pub mask: Base64Bytes,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BluetoothDeviceInfo {
    pub handle: u64,
    /// Means nothing outside this origin, so that sites cannot compare it.
    pub id: String,
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BluetoothAttribute {
    pub handle: u64,
    pub uuid: String,
    /// The property bits of a characteristic; zero for anything else.
    pub properties: u32,
}

impl BluetoothAction {
    pub fn device(&self) -> Option<u64> {
        match self {
            Self::Availability | Self::Devices | Self::RequestDevice { .. } => None,
            Self::Forget { device }
            | Self::Connect { device }
            | Self::Disconnect { device }
            | Self::Services { device, .. }
            | Self::Characteristics { device, .. }
            | Self::Descriptors { device, .. }
            | Self::Read { device, .. }
            | Self::Write { device, .. }
            | Self::Notifications { device, .. } => Some(*device),
        }
    }

    pub(super) fn is_bounded(&self) -> bool {
        match self {
            Self::RequestDevice {
                filters,
                exclusions,
                accept_all,
                optional_services,
            } => {
                filters.len() <= MAX_FILTERS
                    && exclusions.len() <= MAX_FILTERS
                    && filters.is_empty() == *accept_all
                    && filters
                        .iter()
                        .chain(exclusions)
                        .all(BluetoothFilter::is_bounded)
                    && uuids_are_bounded(optional_services)
            }
            Self::Services { uuid, .. }
            | Self::Characteristics { uuid, .. }
            | Self::Descriptors { uuid, .. } => uuid
                .as_ref()
                .is_none_or(|uuid| uuid.len() == MAX_UUID_BYTES),
            Self::Write { value, .. } => value.0.len() <= MAX_ATTRIBUTE_BYTES,
            _ => true,
        }
    }
}

impl BluetoothFilter {
    /// A filter that asks for nothing would match every device.
    fn is_bounded(&self) -> bool {
        let empty = self.services.is_empty()
            && self.name.is_none()
            && self.name_prefix.is_none()
            && self.manufacturers.is_empty();
        !empty
            && uuids_are_bounded(&self.services)
            && text_is_bounded(&self.name)
            && text_is_bounded(&self.name_prefix)
            && self.manufacturers.len() <= MAX_FILTERS
            && self.manufacturers.iter().all(|filter| {
                filter.prefix.0.len() == filter.mask.0.len()
                    && filter.prefix.0.len() <= MAX_TEXT_BYTES
            })
    }
}

fn uuids_are_bounded(uuids: &[String]) -> bool {
    uuids.len() <= MAX_LISTED_UUIDS && uuids.iter().all(|uuid| uuid.len() == MAX_UUID_BYTES)
}
