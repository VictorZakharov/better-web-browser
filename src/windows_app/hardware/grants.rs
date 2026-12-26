//! Which origin may use which device. Nothing is stored: a grant ends with the browser, and one
//! for a USB device without a serial number ends when the device is unplugged, because nothing
//! tells it from another of its kind.

use better_web_browser::renderer_protocol::BluetoothDeviceInfo;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Identity {
    /// A Bluetooth address, which no page ever sees.
    Bluetooth(u64),
    Usb(UsbIdentity),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct UsbIdentity {
    pub(super) vendor: u16,
    pub(super) product: u16,
    pub(super) serial: Option<String>,
    /// Where Windows has the device. Only this tells devices without a serial number apart.
    pub(super) instance: String,
}

impl UsbIdentity {
    pub(super) fn is(&self, other: &Self) -> bool {
        (self.vendor, self.product) == (other.vendor, other.product)
            && match (&self.serial, &other.serial) {
                (Some(own), Some(serial)) => own == serial,
                (None, None) => self.instance == other.instance,
                _ => false,
            }
    }
}

impl Identity {
    fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Bluetooth(own), Self::Bluetooth(address)) => own == address,
            (Self::Usb(own), Self::Usb(device)) => own.is(device),
            _ => false,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Grant {
    pub(super) origin: String,
    pub(super) handle: u64,
    pub(super) identity: Identity,
    pub(super) name: Option<String>,
    /// The identifier that this origin sees.
    id: String,
    /// The GATT services that the page asked for before the user chose.
    pub(super) services: BTreeSet<String>,
}

impl Grant {
    pub(super) fn bluetooth_info(&self) -> BluetoothDeviceInfo {
        BluetoothDeviceInfo {
            handle: self.handle,
            id: self.id.clone(),
            name: self.name.clone(),
        }
    }
}

#[derive(Default)]
pub(super) struct Grants {
    all: Vec<Grant>,
    last: u64,
}

impl Grants {
    /// Picking a device again keeps its number and can only add services.
    pub(super) fn allow(
        &mut self,
        origin: &str,
        identity: Identity,
        name: Option<String>,
        services: impl IntoIterator<Item = String>,
    ) -> Grant {
        let known = self
            .all
            .iter()
            .position(|grant| grant.origin == origin && grant.identity.is(&identity));
        let position = known.unwrap_or_else(|| {
            self.last += 1;
            self.all.push(Grant {
                origin: origin.into(),
                handle: self.last,
                identity: identity.clone(),
                name: None,
                id: random_identifier(),
                services: BTreeSet::new(),
            });
            self.all.len() - 1
        });
        let grant = &mut self.all[position];
        // The device may have moved to another port.
        grant.identity = identity;
        grant.name = name.or(grant.name.take());
        grant.services.extend(services);
        grant.clone()
    }

    /// A number means nothing in the hands of another origin.
    pub(super) fn find<'a>(&'a self, origin: &'a str, handle: u64) -> Option<&'a Grant> {
        self.of(origin).find(|grant| grant.handle == handle)
    }

    pub(super) fn find_usb<'a>(
        &'a self,
        origin: &'a str,
        device: &UsbIdentity,
    ) -> Option<&'a Grant> {
        self.of(origin)
            .find(|grant| matches!(&grant.identity, Identity::Usb(own) if own.is(device)))
    }

    pub(super) fn of<'a>(&'a self, origin: &'a str) -> impl Iterator<Item = &'a Grant> {
        self.all.iter().filter(move |grant| grant.origin == origin)
    }

    pub(super) fn forget(&mut self, origin: &str, handle: u64) {
        self.all
            .retain(|grant| grant.origin != origin || grant.handle != handle);
    }

    /// Returns the grants for the device that sat at this place, of which those without a serial
    /// number are over.
    pub(super) fn unplug(&mut self, instance: &str) -> Vec<Grant> {
        let sits_there = |grant: &Grant| matches!(&grant.identity, Identity::Usb(own) if own.instance == instance);
        let affected = self
            .all
            .iter()
            .filter(|grant| sits_there(grant))
            .cloned()
            .collect();
        self.all.retain(|grant| {
            !sits_there(grant)
                || matches!(&grant.identity, Identity::Usb(own) if own.serial.is_some())
        });
        affected
    }
}

fn random_identifier() -> String {
    use base64::Engine;
    let mut bytes = [0; 16];
    // Without randomness the identifier would tell sites which device it is, so there is none.
    let _ = getrandom::fill(&mut bytes);
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usb(serial: Option<&str>, instance: &str) -> Identity {
        Identity::Usb(UsbIdentity {
            vendor: 1,
            product: 2,
            serial: serial.map(Into::into),
            instance: instance.into(),
        })
    }

    #[test]
    fn a_device_belongs_to_the_origin_that_the_user_chose_it_for() {
        let mut grants = Grants::default();
        let heart = "0000180d".to_string();
        let first = grants.allow("https://a.test", Identity::Bluetooth(7), None, [heart]);
        let other = grants.allow("https://b.test", Identity::Bluetooth(7), None, []);
        assert_ne!(first.handle, other.handle);
        assert_ne!(first.bluetooth_info().id, other.bluetooth_info().id);
        assert!(grants.find("https://b.test", first.handle).is_none());
        assert!(grants.find("https://a.test", other.handle).is_none());
        // Services are per origin too, and add up.
        let again = grants.allow(
            "https://a.test",
            Identity::Bluetooth(7),
            Some("Band".into()),
            ["0000180f".to_string()],
        );
        assert_eq!((again.handle, again.services.len()), (first.handle, 2));
        assert_eq!(again.bluetooth_info().id, first.bluetooth_info().id);
        grants.forget("https://b.test", first.handle);
        assert!(grants.find("https://a.test", first.handle).is_some());
        grants.forget("https://a.test", first.handle);
        assert!(grants.find("https://a.test", first.handle).is_none());
    }

    #[test]
    fn only_a_serial_number_survives_unplugging() {
        let mut grants = Grants::default();
        let origin = "https://a.test";
        let named = grants.allow(origin, usb(Some("X1"), "port 1"), None, []);
        let nameless = grants.allow(origin, usb(None, "port 2"), None, []);
        assert_eq!(grants.unplug("port 1").len(), 1);
        assert_eq!(grants.unplug("port 2").len(), 1);
        assert!(grants.find(origin, nameless.handle).is_none());
        let Identity::Usb(elsewhere) = usb(Some("X1"), "port 3") else {
            unreachable!()
        };
        assert_eq!(
            grants
                .find_usb(origin, &elsewhere)
                .map(|grant| grant.handle),
            Some(named.handle)
        );
        // The same model without a serial number is another device.
        let Identity::Usb(stranger) = usb(None, "port 1") else {
            unreachable!()
        };
        assert!(grants.find_usb(origin, &stranger).is_none());
    }
}
