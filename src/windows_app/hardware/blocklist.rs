//! Devices and attributes that no page may use, whatever the user picks: security keys, whose
//! protection depends on the browser telling them the true origin, and what identifies a device or
//! replaces its firmware. The entries are those of the public registries on 2026-12-26.
//!
//! https://github.com/WebBluetoothCG/registries/blob/master/gatt_blocklist.txt
//! https://github.com/WICG/webusb/blob/main/blocklist.txt

/// The rest of a UUID that the Bluetooth SIG assigned in 16 bits.
const BASE: &str = "-0000-1000-8000-00805f9b34fb";

const GATT: [&str; 9] = [
    "00001812", // Human interface devices: keyboards and security keys.
    "00060000", // Firmware updates.
    "0000fffd", // FIDO.
    "0000fff9", // FIDO.
    "0000fde2", // Security keys.
    "00002a03", // Reconnection address.
    "00002a25", // Serial number.
    "00001530-1212-efde-1523-785feabcd123", // Nordic firmware updates.
    "f000ffc0-0451-4000-b000-000000000000", // Texas Instruments firmware updates.
];
/// Privacy flag, and the configuration of notifications, which has methods of its own.
const GATT_WRITES: [&str; 3] = ["00002a02", "00002902", "00002903"];

fn lists(list: &[&str], uuid: &str) -> bool {
    list.iter().any(|entry| match uuid.strip_prefix(entry) {
        Some(rest) => rest.is_empty() || (entry.len() == 8 && rest == BASE),
        None => false,
    })
}

/// Whether a service, characteristic or descriptor is kept from pages altogether.
pub(super) fn blocks_attribute(uuid: &str) -> bool {
    lists(&GATT, uuid)
}

pub(super) fn blocks_write(uuid: &str) -> bool {
    blocks_attribute(uuid) || lists(&GATT_WRITES, uuid)
}

/// Vendors and products of security keys.
const USB: [(u16, &[u16]); 14] = [
    (
        0x096e,
        &[
            0x0850, 0x0852, 0x0853, 0x0854, 0x0856, 0x0858, 0x085a, 0x085b, 0x0880,
        ],
    ),
    (0x09c3, &[0x0023]),
    (
        0x1050,
        &[
            0x0010, 0x0018, 0x0030, 0x0110, 0x0111, 0x0112, 0x0113, 0x0114, 0x0115, 0x0116, 0x0120,
            0x0200, 0x0211, 0x0401, 0x0402, 0x0403, 0x0404, 0x0405, 0x0406, 0x0407, 0x0410,
        ],
    ),
    (0x10c4, &[0x8acf]),
    (0x18d1, &[0x5026]),
    (0x1a44, &[0x00bb]),
    (0x1d50, &[0x60fc]),
    (0x1e0d, &[0xf1ae, 0xf1d0]),
    (0x1ea8, &[0xf025]),
    (0x20a0, &[0x4287]),
    (0x24dc, &[0x0101]),
    (0x2581, &[0xf1d0]),
    (0x2abe, &[0x1002]),
    (0x2ccf, &[0x0880]),
];

pub(super) fn blocks_usb_device(vendor: u16, product: u16) -> bool {
    USB.iter()
        .any(|(blocked, products)| *blocked == vendor && products.contains(&product))
}

/// Interface classes that a page may not claim, because the system or a safer API speaks for them.
/// https://wicg.github.io/webusb/#has-a-protected-interface-class
pub(super) fn protects_interface_class(class: u8) -> bool {
    const AUDIO: u8 = 0x01;
    const HUMAN_INTERFACE: u8 = 0x03;
    const MASS_STORAGE: u8 = 0x08;
    const SMART_CARD: u8 = 0x0b;
    const VIDEO: u8 = 0x0e;
    const AUDIO_VIDEO: u8 = 0x10;
    const WIRELESS_CONTROLLER: u8 = 0xe0;
    matches!(
        class,
        AUDIO
            | HUMAN_INTERFACE
            | MASS_STORAGE
            | SMART_CARD
            | VIDEO
            | AUDIO_VIDEO
            | WIRELESS_CONTROLLER
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_registries_entries_are_blocked_and_their_neighbours_are_not() {
        for blocked in [
            "00001812-0000-1000-8000-00805f9b34fb",
            "0000fffd-0000-1000-8000-00805f9b34fb",
            "00001530-1212-efde-1523-785feabcd123",
        ] {
            assert!(blocks_attribute(blocked) && blocks_write(blocked));
        }
        // Heart rate, and the HID number with another base.
        for allowed in [
            "0000180d-0000-1000-8000-00805f9b34fb",
            "00001812-1212-efde-1523-785feabcd123",
        ] {
            assert!(!blocks_attribute(allowed) && !blocks_write(allowed));
        }
        let configuration = "00002902-0000-1000-8000-00805f9b34fb";
        assert!(blocks_write(configuration) && !blocks_attribute(configuration));
        assert!(blocks_usb_device(0x1050, 0x0407));
        assert!(!blocks_usb_device(0x1050, 0x0408));
        assert!(!blocks_usb_device(0x2341, 0x0043));
    }

    #[test]
    fn keyboards_disks_and_cameras_cannot_be_claimed() {
        for class in [1, 3, 8, 0x0b, 0x0e, 0x10, 0xe0] {
            assert!(protects_interface_class(class));
        }
        for class in [0, 2, 7, 0x0a, 0xfe, 0xff] {
            assert!(!protects_interface_class(class));
        }
    }
}
