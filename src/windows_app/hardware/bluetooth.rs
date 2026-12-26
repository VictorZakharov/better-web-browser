//! Bluetooth Low Energy through Windows' own stack, which keeps the radio and the pairings.
//! https://learn.microsoft.com/uwp/api/windows.devices.bluetooth

mod filters;
mod gatt;
mod scan;

use super::{Failure, Outcome};
use better_web_browser::renderer_protocol::{DeviceErrorName, DeviceValue};
pub(super) use filters::Wanted;
use std::sync::Once;
use windows::Devices::Bluetooth::BluetoothAdapter;
use windows::Devices::Radios::RadioState;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::GUID;

pub(super) use gatt::Session;
pub(super) use scan::Scan;

/// Every thread that talks to Windows about Bluetooth starts here.
pub(super) fn enter_apartment() {
    thread_local!(static ENTERED: Once = const { Once::new() });
    // SAFETY: The thread belongs to this module and keeps the apartment until it ends.
    ENTERED
        .with(|entered| entered.call_once(|| unsafe { drop(RoInitialize(RO_INIT_MULTITHREADED)) }));
}

fn powered_adapter() -> windows::core::Result<bool> {
    let adapter = BluetoothAdapter::GetDefaultAsync()?.join()?;
    Ok(adapter.IsLowEnergySupported()?
        && adapter.IsCentralRoleSupported()?
        && adapter.GetRadioAsync()?.join()?.State()? == RadioState::On)
}

/// Whether this computer has a radio that is on. A computer without one gives an error instead.
pub(super) fn is_available() -> bool {
    enter_apartment();
    powered_adapter().unwrap_or(false)
}

pub(super) fn availability() -> Outcome {
    Ok(DeviceValue::Available(is_available()))
}

fn uuid_text(uuid: &GUID) -> String {
    let digits = format!("{:032x}", uuid.to_u128());
    format!(
        "{}-{}-{}-{}-{}",
        &digits[..8],
        &digits[8..12],
        &digits[12..16],
        &digits[16..20],
        &digits[20..]
    )
}

/// Reads the text that the page's realm has already checked, but which a renderer could forge.
fn parse_uuid(text: &str) -> Result<GUID, Failure> {
    let bytes = text.as_bytes();
    let shaped = bytes.len() == 36
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => *byte == b'-',
            _ => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
        });
    shaped
        .then(|| u128::from_str_radix(&text.replace('-', ""), 16).ok())
        .flatten()
        .map(GUID::from_u128)
        .ok_or_else(|| Failure::new(DeviceErrorName::NotFound, "Invalid UUID"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuids_keep_their_text() {
        let text = "0000180d-0000-1000-8000-00805f9b34fb";
        assert_eq!(uuid_text(&parse_uuid(text).unwrap()), text);
        for wrong in [
            "",
            "180d",
            "0000180D-0000-1000-8000-00805f9b34fb",
            "0000180d-0000-1000-8000+00805f9b34fb",
            "+000180d-0000-1000-8000-00805f9b34fb",
        ] {
            assert!(parse_uuid(wrong).is_err(), "{wrong}");
        }
    }

    /// Asks Windows, whatever hardware the computer has.
    #[test]
    fn availability_is_an_answer_and_not_a_failure() {
        assert!(matches!(availability(), Ok(DeviceValue::Available(_))));
    }
}
