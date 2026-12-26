//! USB devices that Windows drives with WinUSB, which is what a device made for WebUSB asks for.
//! Descriptors come from the hub, so that every device can be described, whoever drives it.

mod filters;
mod pipe;
mod session;
mod watch;

use super::chooser::{Choices, Closer};
use super::grants::UsbIdentity;
use better_web_browser::renderer_protocol::{
    UsbAlternate, UsbConfiguration, UsbDeviceInfo, UsbEndpoint, UsbEndpointKind, UsbFilter,
    UsbInterface,
};
use nusb::MaybeFuture;
use nusb::descriptors::TransferType;
pub(super) use session::Session;
use std::collections::HashMap;
use std::num::NonZeroU8;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
pub(super) use watch::watch;

const HUB_CLASS: u8 = 0x09;

pub(super) fn identity(device: &nusb::DeviceInfo) -> UsbIdentity {
    UsbIdentity {
        vendor: device.vendor_id(),
        product: device.product_id(),
        serial: device
            .serial_number()
            .filter(|serial| !serial.is_empty())
            .map(Into::into),
        instance: instance(device),
    }
}

fn instance(device: &nusb::DeviceInfo) -> String {
    device.instance_id().to_string_lossy().into_owned()
}

/// Every connected device but the hubs between them.
pub(super) fn connected() -> Vec<nusb::DeviceInfo> {
    nusb::list_devices()
        .wait()
        .map(|devices| {
            devices
                .filter(|device| device.class() != HUB_CLASS)
                .collect()
        })
        .unwrap_or_default()
}

/// What the page may know of a device. The names of its parts take a request each, so the chooser
/// goes without them.
pub(super) fn describe(device: &nusb::DeviceInfo, handle: u64, names: bool) -> UsbDeviceInfo {
    let opened = device.open().wait().ok();
    let name = |index: Option<NonZeroU8>| {
        const ENGLISH: u16 = 0x0409;
        let index = index.filter(|_| names)?;
        opened
            .as_ref()?
            .get_string_descriptor(index, ENGLISH, Duration::from_millis(500))
            .wait()
            .ok()
    };
    let configurations = opened.iter().flat_map(|opened| opened.configurations());
    UsbDeviceInfo {
        handle,
        usb_version: device.usb_version(),
        device_version: device.device_version(),
        class: device.class(),
        subclass: device.subclass(),
        protocol: device.protocol(),
        vendor_id: device.vendor_id(),
        product_id: device.product_id(),
        manufacturer_name: device.manufacturer_string().map(Into::into),
        product_name: device.product_string().map(Into::into),
        serial_number: device.serial_number().map(Into::into),
        active: opened
            .as_ref()
            .and_then(|opened| opened.active_configuration().ok())
            .map(|configuration| configuration.configuration_value()),
        configurations: configurations
            .map(|configuration| UsbConfiguration {
                value: configuration.configuration_value(),
                name: name(configuration.string_index()),
                interfaces: configuration
                    .interfaces()
                    .map(|interface| UsbInterface {
                        number: interface.interface_number(),
                        alternates: interface
                            .alt_settings()
                            .map(|setting| UsbAlternate {
                                setting: setting.alternate_setting(),
                                class: setting.class(),
                                subclass: setting.subclass(),
                                protocol: setting.protocol(),
                                name: name(setting.string_index()),
                                endpoints: setting.endpoints().filter_map(endpoint).collect(),
                            })
                            .collect(),
                    })
                    .collect(),
            })
            .collect(),
    }
}

fn endpoint(descriptor: nusb::descriptors::EndpointDescriptor<'_>) -> Option<UsbEndpoint> {
    Some(UsbEndpoint {
        number: descriptor.address() & 0x0f,
        input: descriptor.address() & 0x80 != 0,
        kind: match descriptor.transfer_type() {
            TransferType::Bulk => UsbEndpointKind::Bulk,
            TransferType::Interrupt => UsbEndpointKind::Interrupt,
            TransferType::Isochronous => UsbEndpointKind::Isochronous,
            TransferType::Control => return None,
        },
        packet_size: descriptor.max_packet_size() as u32,
    })
}

/// Every device by its place, with its number in the chooser. Only a wanted one can be chosen.
type Listed = HashMap<String, (u64, Option<nusb::DeviceInfo>)>;

/// Keeps the chooser's list in step with what is plugged in, until the chooser closes.
#[derive(Clone, Default)]
pub(super) struct Lister(Arc<Mutex<Listed>>);

impl Lister {
    pub(super) fn run(
        &self,
        filters: &[UsbFilter],
        exclusions: &[UsbFilter],
        choices: &Choices,
        closer: &Closer,
    ) {
        while !closer.is_closed() {
            self.refresh(connected(), filters, exclusions, choices);
            for _ in 0..10 {
                if !closer.is_closed() {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    }

    fn refresh(
        &self,
        connected: Vec<nusb::DeviceInfo>,
        filters: &[UsbFilter],
        exclusions: &[UsbFilter],
        choices: &Choices,
    ) {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let present: Vec<String> = connected.iter().map(instance).collect();
        known.retain(|instance, (key, _)| {
            let stays = present.contains(instance);
            if !stays {
                choices.withdraw(*key);
            }
            stays
        });
        for (instance, device) in present.into_iter().zip(connected) {
            if known.contains_key(&instance) {
                continue;
            }
            let key = choices.next_key();
            let description = describe(&device, 0, false);
            let wanted = filters::admits(&description, filters, exclusions);
            if wanted {
                choices.offer(key, &label(&description));
            }
            known.insert(instance, (key, wanted.then_some(device)));
        }
    }

    pub(super) fn device(&self, key: u64) -> Option<nusb::DeviceInfo> {
        let known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        known.values().find(|(known, _)| *known == key)?.1.clone()
    }
}

fn label(device: &UsbDeviceInfo) -> String {
    let named = |name: &Option<String>| name.clone().filter(|name| !name.trim().is_empty());
    match (
        named(&device.product_name),
        named(&device.manufacturer_name),
    ) {
        (Some(product), _) => product,
        (None, Some(maker)) => format!("Device from {maker}"),
        (None, None) => format!(
            "Unknown device {:04x}:{:04x}",
            device.vendor_id, device.product_id
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(in super::super) fn device() -> UsbDeviceInfo {
        let endpoint = |number, input| UsbEndpoint {
            number,
            input,
            kind: UsbEndpointKind::Bulk,
            packet_size: 64,
        };
        UsbDeviceInfo {
            handle: 1,
            usb_version: 0x0210,
            device_version: 0x0100,
            class: 0,
            subclass: 0,
            protocol: 0,
            vendor_id: 0x2341,
            product_id: 0x8036,
            manufacturer_name: Some("Maker".into()),
            product_name: Some("Board".into()),
            serial_number: Some("S1".into()),
            active: Some(1),
            configurations: vec![UsbConfiguration {
                value: 1,
                name: None,
                interfaces: vec![UsbInterface {
                    number: 2,
                    alternates: vec![UsbAlternate {
                        setting: 0,
                        class: 0xff,
                        subclass: 0,
                        protocol: 0,
                        name: None,
                        endpoints: vec![endpoint(4, false), endpoint(5, true)],
                    }],
                }],
            }],
        }
    }

    #[test]
    fn a_device_without_a_name_can_still_be_told_apart() {
        let mut device = device();
        assert_eq!(label(&device), "Board");
        device.product_name = Some(" ".into());
        assert_eq!(label(&device), "Device from Maker");
        device.manufacturer_name = None;
        assert_eq!(label(&device), "Unknown device 2341:8036");
    }

    /// Reads the descriptors of whatever this computer has, without opening a single device.
    #[test]
    fn connected_devices_can_be_described() {
        for device in connected() {
            let description = describe(&device, 1, false);
            assert_ne!(description.class, HUB_CLASS);
            for configuration in &description.configurations {
                assert!(
                    configuration
                        .interfaces
                        .iter()
                        .all(|interface| { !interface.alternates.is_empty() })
                );
            }
        }
    }
}
