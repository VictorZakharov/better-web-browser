//! One document's use of one USB device: what it has opened, claimed and selected.
//! https://wicg.github.io/webusb/#usbdevice-interface

use super::super::{Failure, Outcome, blocklist, reply::Reply};
use super::pipe::{Pipe, Transfer, status};
use super::{connected, describe, identity};
use crate::windows_app::hardware::grants::UsbIdentity;
use better_web_browser::renderer_protocol::{
    Base64Bytes, DeviceErrorName, DeviceValue, UsbAction, UsbAlternate, UsbDeviceInfo,
    UsbEndpointKind, UsbRecipient, UsbRequestType, UsbSetup,
};
use nusb::transfer::{ControlIn, ControlOut, ControlType, Recipient};
use nusb::{Device, Interface, MaybeFuture};
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

/// The longest that a device may take over a control request.
/// https://www.usb.org/document-library/usb-20-specification (9.2.6.1)
const CONTROL_TIMEOUT: Duration = Duration::from_secs(5);

pub(in super::super) struct Session {
    identity: UsbIdentity,
    open: Option<Open>,
}

struct Open {
    device: Device,
    description: UsbDeviceInfo,
    claimed: BTreeMap<u8, Claimed>,
}

struct Claimed {
    // The pipes go first: they hold on to the interface.
    pipes: HashMap<u8, Pipe>,
    setting: u8,
    interface: Interface,
}

impl Session {
    pub(in super::super) fn new(identity: UsbIdentity) -> Self {
        Self {
            identity,
            open: None,
        }
    }

    /// Transfers answer later, when the device does. Everything else is over on return.
    pub(in super::super) fn serve(&mut self, action: UsbAction, reply: Reply) {
        let outcome = match action {
            UsbAction::TransferIn {
                endpoint, length, ..
            } => self.transfer(endpoint | 0x80, Transfer::In(length as usize), &reply),
            UsbAction::TransferOut { endpoint, data, .. } => {
                self.transfer(endpoint, Transfer::Out(data.0), &reply)
            }
            UsbAction::ClearHalt {
                endpoint, input, ..
            } => {
                let address = endpoint | if input { 0x80 } else { 0 };
                self.transfer(address, Transfer::ClearHalt, &reply)
            }
            action => self.run(action).map(Some),
        };
        match outcome {
            Ok(None) => {}
            Ok(Some(value)) => reply.send(Ok(value)),
            Err(failure) => reply.send(Err(failure)),
        }
    }

    fn run(&mut self, action: UsbAction) -> Outcome {
        match action {
            UsbAction::Open { .. } => self.open()?,
            UsbAction::Close { .. } => self.open = None,
            UsbAction::Reset { .. } => {
                // WinUSB cannot do it. Chrome on Windows gives the same answer.
                self.opened()?;
                return Err(Failure::network("Unable to reset the device."));
            }
            UsbAction::SelectConfiguration { value, .. } => {
                self.opened()?.select_configuration(value)?;
            }
            UsbAction::Claim { interface, .. } => self.opened()?.claim(interface)?,
            UsbAction::Release { interface, .. } => {
                self.opened()?
                    .claimed
                    .remove(&interface)
                    .ok_or_else(unclaimed)?;
            }
            UsbAction::SelectAlternate {
                interface, setting, ..
            } => self.opened()?.select_alternate(interface, setting)?,
            UsbAction::ControlIn { setup, length, .. } => {
                return self.opened()?.control_in(setup, length);
            }
            UsbAction::ControlOut { setup, data, .. } => {
                return self.opened()?.control_out(setup, &data.0);
            }
            _ => return Err(Failure::network("Not a request to an open device")),
        }
        Ok(DeviceValue::Done)
    }

    fn open(&mut self) -> Result<(), Failure> {
        if self.open.is_some() {
            return Ok(());
        }
        // A device with a serial number may have moved to another port since the user chose it.
        let found = connected()
            .into_iter()
            .find(|device| identity(device).is(&self.identity))
            .ok_or_else(|| {
                Failure::new(DeviceErrorName::NotFound, "The device was disconnected.")
            })?;
        let device = found
            .open()
            .wait()
            .map_err(|_| Failure::network("Access denied."))?;
        self.open = Some(Open {
            device,
            description: describe(&found, 0, false),
            claimed: BTreeMap::new(),
        });
        Ok(())
    }

    fn opened(&mut self) -> Result<&mut Open, Failure> {
        self.open.as_mut().ok_or_else(|| {
            Failure::new(
                DeviceErrorName::InvalidState,
                "The device must be opened first.",
            )
        })
    }

    fn transfer(
        &mut self,
        address: u8,
        transfer: Transfer,
        reply: &Reply,
    ) -> Result<Option<DeviceValue>, Failure> {
        self.opened()?
            .pipe(address)?
            .submit(transfer, reply.clone());
        Ok(None)
    }
}

fn unclaimed() -> Failure {
    Failure::new(
        DeviceErrorName::InvalidState,
        "The specified interface has not been claimed.",
    )
}

impl Open {
    fn alternates(&self, interface: u8) -> &[UsbAlternate] {
        self.description
            .configurations
            .iter()
            .filter(|configuration| Some(configuration.value) == self.description.active)
            .flat_map(|configuration| &configuration.interfaces)
            .find(|candidate| candidate.number == interface)
            .map_or(&[], |interface| &interface.alternates)
    }

    /// WinUSB leaves a device in the configuration that Windows gave it.
    fn select_configuration(&mut self, value: u8) -> Result<(), Failure> {
        if self.description.active == Some(value) {
            // Selecting it again releases every interface.
            self.claimed.clear();
            return Ok(());
        }
        let known = self
            .description
            .configurations
            .iter()
            .any(|configuration| configuration.value == value);
        Err(match known {
            true => Failure::network("Unable to set device configuration."),
            false => Failure::new(
                DeviceErrorName::NotFound,
                "The configuration value provided is not supported by the device.",
            ),
        })
    }

    fn claim(&mut self, number: u8) -> Result<(), Failure> {
        if self.claimed.contains_key(&number) {
            return Ok(());
        }
        let alternates = self.alternates(number);
        if alternates.is_empty() {
            return Err(Failure::new(
                DeviceErrorName::NotFound,
                "The interface number provided is not supported by the device in its current configuration.",
            ));
        }
        if is_protected(alternates) {
            return Err(Failure::new(
                DeviceErrorName::Security,
                "The requested interface implements a protected class.",
            ));
        }
        let interface = self
            .device
            .claim_interface(number)
            .wait()
            .map_err(|_| Failure::network("Unable to claim interface."))?;
        self.claimed.insert(
            number,
            Claimed {
                pipes: HashMap::new(),
                setting: interface.get_alt_setting(),
                interface,
            },
        );
        Ok(())
    }

    fn select_alternate(&mut self, number: u8, setting: u8) -> Result<(), Failure> {
        let known = self
            .alternates(number)
            .iter()
            .any(|alternate| alternate.setting == setting);
        let claimed = self.claimed.get_mut(&number).ok_or_else(unclaimed)?;
        if !known {
            return Err(Failure::new(
                DeviceErrorName::NotFound,
                "The alternate setting provided is not supported by the device in its current configuration.",
            ));
        }
        // The endpoints of the earlier setting go away, and their transfers with them.
        claimed.pipes.clear();
        let failed = || Failure::network("Unable to set device interface.");
        // Their threads let go of the interface within moments.
        for _ in 0..50 {
            if claimed.interface.set_alt_setting(setting).wait().is_ok() {
                claimed.setting = setting;
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Err(failed())
    }

    fn pipe(&mut self, address: u8) -> Result<&Pipe, Failure> {
        let (owner, kind) = self.endpoint(address)?;
        let claimed = self.claimed.get_mut(&owner).ok_or_else(unclaimed)?;
        match claimed.pipes.entry(address) {
            Entry::Occupied(pipe) => Ok(pipe.into_mut()),
            Entry::Vacant(place) => {
                Ok(place.insert(Pipe::open(&claimed.interface, address, kind)?))
            }
        }
    }

    /// The claimed interface that has this endpoint now, and what kind of endpoint it is.
    fn endpoint(&self, address: u8) -> Result<(u8, UsbEndpointKind), Failure> {
        self.claimed
            .iter()
            .find_map(|(number, claimed)| {
                self.alternates(*number)
                    .iter()
                    .filter(|alternate| alternate.setting == claimed.setting)
                    .flat_map(|alternate| &alternate.endpoints)
                    .find(|endpoint| {
                        endpoint.number == address & 0x0f && endpoint.input == (address & 0x80 != 0)
                    })
                    .map(|endpoint| (*number, endpoint.kind))
            })
            .ok_or_else(|| {
                Failure::new(
                    DeviceErrorName::NotFound,
                    "The specified endpoint is not part of a claimed and selected alternate interface.",
                )
            })
    }

    /// The interface through which WinUSB sends a control request. Requests to the device as a
    /// whole need none of the page's own, so one is borrowed for the moment.
    fn control_interface(&self, setup: UsbSetup) -> Result<Interface, Failure> {
        let low = setup.index as u8;
        let owner = match setup.recipient {
            UsbRecipient::Interface => Some(low),
            UsbRecipient::Endpoint => Some(self.endpoint(low)?.0),
            UsbRecipient::Device | UsbRecipient::Other => None,
        };
        if let Some(owner) = owner {
            let claimed = self.claimed.get(&owner).ok_or_else(unclaimed)?;
            return Ok(claimed.interface.clone());
        }
        if let Some(claimed) = self.claimed.values().next() {
            return Ok(claimed.interface.clone());
        }
        self.description
            .configurations
            .iter()
            .filter(|configuration| Some(configuration.value) == self.description.active)
            .flat_map(|configuration| &configuration.interfaces)
            .filter(|interface| !is_protected(&interface.alternates))
            .find_map(|interface| self.device.claim_interface(interface.number).wait().ok())
            .ok_or_else(|| Failure::network("A transfer error has occurred."))
    }

    fn control_in(&self, setup: UsbSetup, length: u16) -> Outcome {
        let (control_type, recipient) = kinds(setup);
        let result = self
            .control_interface(setup)?
            .control_in(
                ControlIn {
                    control_type,
                    recipient,
                    request: setup.request,
                    value: setup.value,
                    index: setup.index,
                    length,
                },
                CONTROL_TIMEOUT,
            )
            .wait();
        let (data, result) = match result {
            Ok(data) => (data, Ok(())),
            Err(error) => (Vec::new(), Err(error)),
        };
        Ok(DeviceValue::UsbIn {
            status: status(result)?,
            data: Base64Bytes(data),
        })
    }

    fn control_out(&self, setup: UsbSetup, data: &[u8]) -> Outcome {
        let (control_type, recipient) = kinds(setup);
        let result = self
            .control_interface(setup)?
            .control_out(
                ControlOut {
                    control_type,
                    recipient,
                    request: setup.request,
                    value: setup.value,
                    index: setup.index,
                    data,
                },
                CONTROL_TIMEOUT,
            )
            .wait();
        let written = if result.is_ok() { data.len() as u32 } else { 0 };
        Ok(DeviceValue::UsbOut {
            status: status(result)?,
            written,
        })
    }
}

fn is_protected(alternates: &[UsbAlternate]) -> bool {
    alternates
        .iter()
        .any(|alternate| blocklist::protects_interface_class(alternate.class))
}

fn kinds(setup: UsbSetup) -> (ControlType, Recipient) {
    let control_type = match setup.request_type {
        UsbRequestType::Standard => ControlType::Standard,
        UsbRequestType::Class => ControlType::Class,
        UsbRequestType::Vendor => ControlType::Vendor,
    };
    let recipient = match setup.recipient {
        UsbRecipient::Device => Recipient::Device,
        UsbRecipient::Interface => Recipient::Interface,
        UsbRecipient::Endpoint => Recipient::Endpoint,
        UsbRecipient::Other => Recipient::Other,
    };
    (control_type, recipient)
}
