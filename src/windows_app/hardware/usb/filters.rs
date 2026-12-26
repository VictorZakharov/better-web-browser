//! Which devices a page's filters admit to the chooser.
//! https://wicg.github.io/webusb/#enumeration

use crate::windows_app::hardware::blocklist;
use better_web_browser::renderer_protocol::{UsbDeviceInfo, UsbFilter};

pub(super) fn admits(
    device: &UsbDeviceInfo,
    filters: &[UsbFilter],
    exclusions: &[UsbFilter],
) -> bool {
    !blocklist::blocks_usb_device(device.vendor_id, device.product_id)
        && (filters.is_empty() || filters.iter().any(|filter| matches(filter, device)))
        && !exclusions.iter().any(|filter| matches(filter, device))
}

fn matches(filter: &UsbFilter, device: &UsbDeviceInfo) -> bool {
    let is = |wanted: Option<u8>, actual: u8| wanted.is_none_or(|wanted| wanted == actual);
    let class_matches = |class, subclass, protocol| {
        is(filter.class_code, class)
            && is(filter.subclass_code, subclass)
            && is(filter.protocol_code, protocol)
    };
    filter
        .vendor_id
        .is_none_or(|vendor| vendor == device.vendor_id)
        && filter
            .product_id
            .is_none_or(|product| product == device.product_id)
        && filter
            .serial_number
            .as_ref()
            .is_none_or(|serial| device.serial_number.as_ref() == Some(serial))
        // The class is that of the device or of any interface.
        && (class_matches(device.class, device.subclass, device.protocol)
            || device
                .configurations
                .iter()
                .flat_map(|configuration| &configuration.interfaces)
                .flat_map(|interface| &interface.alternates)
                .any(|setting| class_matches(setting.class, setting.subclass, setting.protocol)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows_app::hardware::usb::tests::device;

    #[test]
    fn filters_look_at_the_device_and_at_its_interfaces() {
        let device = device();
        let filter = |vendor, product, class| UsbFilter {
            vendor_id: vendor,
            product_id: product,
            class_code: class,
            ..Default::default()
        };
        assert!(admits(&device, &[], &[]));
        assert!(admits(&device, &[filter(Some(0x2341), None, None)], &[]));
        assert!(!admits(&device, &[filter(Some(0x2342), None, None)], &[]));
        assert!(!admits(
            &device,
            &[filter(Some(0x2341), Some(9), None)],
            &[]
        ));
        // Class 0xff is only that of an interface.
        assert!(admits(&device, &[filter(None, None, Some(0xff))], &[]));
        assert!(!admits(&device, &[filter(None, None, Some(0x07))], &[]));
        assert!(!admits(&device, &[], &[filter(Some(0x2341), None, None)]));
        let serial = |serial: &str| UsbFilter {
            serial_number: Some(serial.into()),
            ..Default::default()
        };
        assert!(admits(&device, &[serial("S1")], &[]));
        assert!(!admits(&device, &[serial("S2")], &[]));
    }

    #[test]
    fn a_security_key_is_never_offered() {
        let mut key = device();
        (key.vendor_id, key.product_id) = (0x1050, 0x0407);
        assert!(!admits(&key, &[], &[]));
    }
}
