//! One document's connection to one device. It lives on its own thread, because Windows takes up
//! to half a minute to find that a device is out of reach.

use super::super::{Failure, Outcome, blocklist, reply::Reply};
use super::scan::read_buffer;
use super::{enter_apartment, parse_uuid, uuid_text};
use better_web_browser::renderer_protocol::{
    Base64Bytes, BluetoothAction, BluetoothAttribute, DeviceErrorName, DeviceEvent, DeviceValue,
};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Devices::Bluetooth::GenericAttributeProfile::*;
use windows::Devices::Bluetooth::{
    BluetoothCacheMode, BluetoothConnectionStatus, BluetoothLEDevice,
};
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::{DataWriter, IBuffer};
use windows::core::GUID;

const MAX_ATTRIBUTES: usize = 4096;

pub(in super::super) struct Session {
    device: u64,
    address: u64,
    events: Reply,
    connection: Option<Connection>,
    /// Never goes back, so that a number from an earlier connection stays invalid.
    last_attribute: u64,
}

struct Connection {
    device: BluetoothLEDevice,
    session: GattSession,
    status_token: i64,
    /// Cleared by whoever ends the connection first, so that the page hears of it once.
    alive: Arc<AtomicBool>,
    attributes: HashMap<u64, Attribute>,
}

enum Attribute {
    Service(GattDeviceService),
    Characteristic(GattCharacteristic, Option<i64>),
    Descriptor(GattDescriptor),
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        let _ = self.device.RemoveConnectionStatusChanged(self.status_token);
        for attribute in self.attributes.values() {
            match attribute {
                Attribute::Characteristic(characteristic, Some(token)) => {
                    let _ = characteristic.RemoveValueChanged(*token);
                }
                Attribute::Service(service) => {
                    let _ = service.Close();
                }
                _ => {}
            }
        }
        // Windows ends the radio link once nobody uses the device any more.
        let _ = self.session.SetMaintainConnection(false);
        let _ = self.session.Close();
        let _ = self.device.Close();
    }
}

fn disconnected() -> Failure {
    Failure::network("GATT Server is disconnected. Connect first with `device.gatt.connect`.")
}

fn system(error: windows::core::Error) -> Failure {
    Failure::network(format!("Windows reported 0x{:08x}", error.code().0))
}

fn check(status: GattCommunicationStatus) -> Result<(), Failure> {
    match status {
        GattCommunicationStatus::Success => Ok(()),
        GattCommunicationStatus::AccessDenied => Err(Failure::new(
            DeviceErrorName::Security,
            "Windows does not let programs use this attribute",
        )),
        GattCommunicationStatus::ProtocolError => Err(Failure::new(
            DeviceErrorName::NotSupported,
            "The device refused the operation",
        )),
        _ => Err(Failure::network("The device is out of reach")),
    }
}

impl Session {
    pub(in super::super) fn new(device: u64, address: u64, events: Reply) -> Self {
        enter_apartment();
        Self {
            device,
            address,
            events,
            connection: None,
            last_attribute: 0,
        }
    }

    /// `allowed` are the services that the page named before the user chose the device.
    pub(in super::super) fn run(
        &mut self,
        action: BluetoothAction,
        allowed: &BTreeSet<String>,
    ) -> Outcome {
        match action {
            BluetoothAction::Connect { .. } => self.connect(),
            BluetoothAction::Disconnect { .. } => {
                self.connection = None;
                Ok(DeviceValue::Done)
            }
            BluetoothAction::Services { uuid, .. } => self.services(uuid, allowed),
            BluetoothAction::Characteristics { service, uuid, .. } => {
                self.characteristics(service, uuid)
            }
            BluetoothAction::Descriptors {
                characteristic,
                uuid,
                ..
            } => self.descriptors(characteristic, uuid),
            BluetoothAction::Read { attribute, .. } => self.read(attribute),
            BluetoothAction::Write {
                attribute,
                value,
                response,
                ..
            } => self.write(attribute, &value.0, response),
            BluetoothAction::Notifications {
                characteristic, on, ..
            } => self.notifications(characteristic, on),
            _ => Err(Failure::network("Not a request to a connected device")),
        }
    }

    fn connect(&mut self) -> Outcome {
        if self.live().is_ok() {
            return Ok(DeviceValue::Done);
        }
        self.connection = None;
        let gone = || Failure::network("Bluetooth device is no longer in range");
        // Windows gives no object at all for a device that it has not seen lately.
        let device = BluetoothLEDevice::FromBluetoothAddressAsync(self.address)
            .and_then(|pending| pending.join())
            .map_err(|_| gone())?;
        let session = GattSession::FromDeviceIdAsync(&device.BluetoothDeviceId().map_err(system)?)
            .and_then(|pending| pending.join())
            .map_err(system)?;
        session.SetMaintainConnection(true).map_err(system)?;
        let alive = Arc::new(AtomicBool::new(true));
        let (flag, events, handle) = (Arc::clone(&alive), self.events.clone(), self.device);
        let status_token = device
            .ConnectionStatusChanged(&TypedEventHandler::new(
                move |device: windows::core::Ref<BluetoothLEDevice>, _| {
                    let status = device.ok()?.ConnectionStatus()?;
                    if status == BluetoothConnectionStatus::Disconnected
                        && flag.swap(false, Ordering::AcqRel)
                    {
                        events.event(DeviceEvent::BluetoothDisconnected { device: handle });
                    }
                    Ok(())
                },
            ))
            .map_err(system)?;
        let connection = Connection {
            device,
            session,
            status_token,
            alive,
            attributes: HashMap::new(),
        };
        // There is no call that connects: asking the device for its services does.
        let result = connection
            .device
            .GetGattServicesWithCacheModeAsync(BluetoothCacheMode::Uncached)
            .and_then(|pending| pending.join())
            .map_err(system)?;
        check(result.Status().map_err(system)?).map_err(|_| gone())?;
        if !connection.alive.load(Ordering::Acquire) {
            return Err(gone());
        }
        self.connection = Some(connection);
        Ok(DeviceValue::Done)
    }

    fn live(&mut self) -> Result<&mut Connection, Failure> {
        self.connection
            .as_mut()
            .filter(|connection| connection.alive.load(Ordering::Acquire))
            .ok_or_else(disconnected)
    }

    fn attribute(&mut self, handle: u64) -> Result<&mut Attribute, Failure> {
        self.live()?.attributes.get_mut(&handle).ok_or_else(|| {
            Failure::new(
                DeviceErrorName::InvalidState,
                "The attribute belongs to an earlier connection",
            )
        })
    }

    /// Gives numbers to what the device listed, without what no page may use.
    fn list(
        &mut self,
        kind: &str,
        wanted: Option<&str>,
        found: Vec<(GUID, u32, Attribute)>,
    ) -> Outcome {
        let mut listed = Vec::new();
        for (uuid, properties, attribute) in found {
            let uuid = uuid_text(&uuid);
            if blocklist::blocks_attribute(&uuid) || wanted.is_some_and(|wanted| wanted != uuid) {
                continue;
            }
            self.last_attribute += 1;
            let handle = self.last_attribute;
            let attributes = &mut self.live()?.attributes;
            if attributes.len() >= MAX_ATTRIBUTES {
                return Err(Failure::network("The device has too many attributes"));
            }
            attributes.insert(handle, attribute);
            listed.push(BluetoothAttribute {
                handle,
                uuid,
                properties,
            });
        }
        if listed.is_empty() {
            let message = match wanted {
                Some(uuid) => format!("No {kind} matching UUID {uuid} found."),
                None => format!("No {kind} found."),
            };
            return Err(Failure::new(DeviceErrorName::NotFound, message));
        }
        Ok(DeviceValue::Attributes(listed))
    }

    fn services(&mut self, uuid: Option<String>, allowed: &BTreeSet<String>) -> Outcome {
        if let Some(uuid) = &uuid {
            parse_uuid(uuid)?;
            refuse_blocked(uuid)?;
        }
        let permitted = match &uuid {
            Some(uuid) => allowed.contains(uuid),
            None => !allowed.is_empty(),
        };
        if !permitted {
            return Err(Failure::new(
                DeviceErrorName::Security,
                "Origin is not allowed to access the service. Tip: Add the service UUID to 'optionalServices' in requestDevice() options.",
            ));
        }
        let result = self
            .live()?
            .device
            .GetGattServicesWithCacheModeAsync(BluetoothCacheMode::Cached)
            .and_then(|pending| pending.join())
            .map_err(system)?;
        check(result.Status().map_err(system)?)?;
        let mut found = Vec::new();
        for service in result.Services().map_err(system)? {
            let id = service.Uuid().map_err(system)?;
            if allowed.contains(&uuid_text(&id)) {
                found.push((id, 0, Attribute::Service(service)));
            }
        }
        self.list("Services", uuid.as_deref(), found)
    }

    fn characteristics(&mut self, service: u64, uuid: Option<String>) -> Outcome {
        if let Some(uuid) = &uuid {
            refuse_blocked(uuid)?;
        }
        let Attribute::Service(service) = self.attribute(service)? else {
            return Err(disconnected());
        };
        let result = service
            .GetCharacteristicsWithCacheModeAsync(BluetoothCacheMode::Uncached)
            .and_then(|pending| pending.join())
            .map_err(system)?;
        check(result.Status().map_err(system)?)?;
        let mut found = Vec::new();
        for characteristic in result.Characteristics().map_err(system)? {
            found.push((
                characteristic.Uuid().map_err(system)?,
                characteristic.CharacteristicProperties().map_err(system)?.0,
                Attribute::Characteristic(characteristic, None),
            ));
        }
        self.list("Characteristics", uuid.as_deref(), found)
    }

    fn descriptors(&mut self, characteristic: u64, uuid: Option<String>) -> Outcome {
        if let Some(uuid) = &uuid {
            refuse_blocked(uuid)?;
        }
        let Attribute::Characteristic(characteristic, _) = self.attribute(characteristic)? else {
            return Err(disconnected());
        };
        let result = characteristic
            .GetDescriptorsWithCacheModeAsync(BluetoothCacheMode::Uncached)
            .and_then(|pending| pending.join())
            .map_err(system)?;
        check(result.Status().map_err(system)?)?;
        let mut found = Vec::new();
        for descriptor in result.Descriptors().map_err(system)? {
            found.push((
                descriptor.Uuid().map_err(system)?,
                0,
                Attribute::Descriptor(descriptor),
            ));
        }
        self.list("Descriptors", uuid.as_deref(), found)
    }

    fn read(&mut self, attribute: u64) -> Outcome {
        let pending = match self.attribute(attribute)? {
            Attribute::Characteristic(characteristic, _) => {
                characteristic.ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached)
            }
            Attribute::Descriptor(descriptor) => {
                descriptor.ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached)
            }
            Attribute::Service(_) => return Err(disconnected()),
        };
        let result = pending.and_then(|pending| pending.join()).map_err(system)?;
        check(result.Status().map_err(system)?)?;
        let bytes = result.Value().and_then(|value| read_buffer(&value));
        Ok(DeviceValue::Bytes(Base64Bytes(bytes.map_err(system)?)))
    }

    fn write(&mut self, attribute: u64, value: &[u8], response: Option<bool>) -> Outcome {
        let buffer = buffer(value).map_err(system)?;
        let attribute = self.attribute(attribute)?;
        let uuid = match attribute {
            Attribute::Characteristic(characteristic, _) => characteristic.Uuid(),
            Attribute::Descriptor(descriptor) => descriptor.Uuid(),
            Attribute::Service(_) => return Err(disconnected()),
        };
        if blocklist::blocks_write(&uuid_text(&uuid.map_err(system)?)) {
            return Err(blocked());
        }
        let pending = match attribute {
            Attribute::Characteristic(characteristic, _) => {
                let properties = characteristic.CharacteristicProperties().map_err(system)?;
                let confirmed = properties.contains(GattCharacteristicProperties::Write);
                let option = if response.unwrap_or(confirmed) {
                    GattWriteOption::WriteWithResponse
                } else {
                    GattWriteOption::WriteWithoutResponse
                };
                characteristic.WriteValueWithOptionAsync(&buffer, option)
            }
            Attribute::Descriptor(descriptor) => descriptor.WriteValueAsync(&buffer),
            Attribute::Service(_) => return Err(disconnected()),
        };
        check(pending.and_then(|pending| pending.join()).map_err(system)?)?;
        Ok(DeviceValue::Done)
    }

    fn notifications(&mut self, handle: u64, on: bool) -> Outcome {
        let (device, events) = (self.device, self.events.clone());
        let Attribute::Characteristic(characteristic, token) = self.attribute(handle)? else {
            return Err(disconnected());
        };
        if token.is_some() == on {
            return Ok(DeviceValue::Done);
        }
        let properties = characteristic.CharacteristicProperties().map_err(system)?;
        let setting = match on {
            false => GattClientCharacteristicConfigurationDescriptorValue::None,
            true if properties.contains(GattCharacteristicProperties::Notify) => {
                GattClientCharacteristicConfigurationDescriptorValue::Notify
            }
            true if properties.contains(GattCharacteristicProperties::Indicate) => {
                GattClientCharacteristicConfigurationDescriptorValue::Indicate
            }
            true => {
                return Err(Failure::new(
                    DeviceErrorName::NotSupported,
                    "The characteristic does not support notifications.",
                ));
            }
        };
        if on {
            // Listening comes first: the device may send at once.
            *token = Some(
                characteristic
                    .ValueChanged(&TypedEventHandler::new(
                        move |_, event: windows::core::Ref<GattValueChangedEventArgs>| {
                            let value = read_buffer(&event.ok()?.CharacteristicValue()?)?;
                            events.event(DeviceEvent::BluetoothValue {
                                device,
                                characteristic: handle,
                                value: Base64Bytes(value),
                            });
                            Ok(())
                        },
                    ))
                    .map_err(system)?,
            );
        }
        let changed = characteristic
            .WriteClientCharacteristicConfigurationDescriptorAsync(setting)
            .and_then(|pending| pending.join())
            .map_err(system)
            .and_then(check);
        if (!on || changed.is_err())
            && let Some(token) = token.take()
        {
            let _ = characteristic.RemoveValueChanged(token);
        }
        changed.map(|()| DeviceValue::Done)
    }
}

fn blocked() -> Failure {
    Failure::new(
        DeviceErrorName::Security,
        "The attribute is on the list of those that no page may use",
    )
}

fn refuse_blocked(uuid: &str) -> Result<(), Failure> {
    match blocklist::blocks_attribute(uuid) {
        true => Err(blocked()),
        false => Ok(()),
    }
}

fn buffer(bytes: &[u8]) -> windows::core::Result<IBuffer> {
    let writer = DataWriter::new()?;
    writer.WriteBytes(bytes)?;
    writer.DetachBuffer()
}
