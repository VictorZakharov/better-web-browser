//! Looks for devices while the chooser is open, and no longer.

use super::super::chooser::Choices;
use super::filters::{Advertised, Wanted};
use super::{enter_apartment, uuid_text};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use windows::Devices::Bluetooth::Advertisement::{
    BluetoothLEAdvertisementReceivedEventArgs, BluetoothLEAdvertisementWatcher,
    BluetoothLEScanningMode,
};
use windows::Devices::Bluetooth::{
    BluetoothCacheMode, BluetoothConnectionStatus, BluetoothLEDevice,
};
use windows::Devices::Enumeration::DeviceInformation;
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::{DataReader, IBuffer};
use windows::core::Result;

const MAX_DEVICES: usize = 1024;

type Seen = Arc<Mutex<HashMap<u64, Advertised>>>;

pub(in super::super) struct Scan {
    watcher: BluetoothLEAdvertisementWatcher,
    token: i64,
    seen: Seen,
}

impl Scan {
    /// Offers every device that the page wants, by its address.
    pub(in super::super) fn start(wanted: Wanted, choices: Choices) -> Result<Self> {
        enter_apartment();
        let wanted = Arc::new(wanted);
        let seen = Seen::default();
        let watcher = BluetoothLEAdvertisementWatcher::new()?;
        // Active scanning also gets the second half of what a device says, often with its name.
        watcher.SetScanningMode(BluetoothLEScanningMode::Active)?;
        let (known, filter, offered) = (Arc::clone(&seen), Arc::clone(&wanted), choices.clone());
        let token = watcher.Received(&TypedEventHandler::new(
            move |_, event: windows::core::Ref<BluetoothLEAdvertisementReceivedEventArgs>| {
                let event = event.ok()?;
                note(
                    &known,
                    &filter,
                    &offered,
                    event.BluetoothAddress()?,
                    |device| read_advertisement(event, device),
                )
            },
        ))?;
        watcher.Start()?;
        let scan = Self {
            watcher,
            token,
            seen: Arc::clone(&seen),
        };
        // A device that is already connected no longer advertises. One that does not answer is
        // left out, which is no reason to fail the scan.
        let _ = offer_connected(&seen, &wanted, &choices);
        Ok(scan)
    }

    pub(in super::super) fn name(&self, address: u64) -> Option<String> {
        let seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.get(&address)?.name.clone()
    }
}

impl Drop for Scan {
    fn drop(&mut self) {
        let _ = self.watcher.RemoveReceived(self.token);
        let _ = self.watcher.Stop();
    }
}

fn note(
    seen: &Seen,
    wanted: &Wanted,
    choices: &Choices,
    address: u64,
    read: impl FnOnce(&mut Advertised) -> Result<()>,
) -> Result<()> {
    let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
    if seen.len() >= MAX_DEVICES && !seen.contains_key(&address) {
        return Ok(());
    }
    let device = seen.entry(address).or_default();
    let before = device.clone();
    let fresh = before == Advertised::default();
    read(device)?;
    if !fresh && *device == before {
        return Ok(());
    }
    if wanted.admits(device) {
        choices.offer(address, device.name.as_deref().unwrap_or_default());
    } else {
        // A later part can bring what an exclusion filter names.
        choices.withdraw(address);
    }
    Ok(())
}

fn read_advertisement(
    event: &BluetoothLEAdvertisementReceivedEventArgs,
    device: &mut Advertised,
) -> Result<()> {
    let advertisement = event.Advertisement()?;
    let name = advertisement.LocalName()?.to_string();
    if !name.is_empty() {
        device.name = Some(name);
    }
    for service in advertisement.ServiceUuids()? {
        device.services.insert(uuid_text(&service));
    }
    for data in advertisement.ManufacturerData()? {
        device
            .manufacturers
            .insert(data.CompanyId()?, read_buffer(&data.Data()?)?);
    }
    Ok(())
}

fn offer_connected(seen: &Seen, wanted: &Wanted, choices: &Choices) -> Result<()> {
    let selector = BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(
        BluetoothConnectionStatus::Connected,
    )?;
    for information in DeviceInformation::FindAllAsyncAqsFilter(&selector)?.join()? {
        let _ = offer_one(seen, wanted, choices, &information);
    }
    Ok(())
}

fn offer_one(
    seen: &Seen,
    wanted: &Wanted,
    choices: &Choices,
    information: &DeviceInformation,
) -> Result<()> {
    let device = BluetoothLEDevice::FromIdAsync(&information.Id()?)?.join()?;
    let name = device.Name()?.to_string();
    let services = device
        .GetGattServicesWithCacheModeAsync(BluetoothCacheMode::Cached)?
        .join()?
        .Services()?;
    note(seen, wanted, choices, device.BluetoothAddress()?, |known| {
        known.name = Some(name).filter(|name| !name.is_empty());
        for service in &services {
            known.services.insert(uuid_text(&service.Uuid()?));
        }
        Ok(())
    })
}

pub(super) fn read_buffer(buffer: &IBuffer) -> Result<Vec<u8>> {
    let mut bytes = vec![0; buffer.Length()? as usize];
    DataReader::FromBuffer(buffer)?.ReadBytes(&mut bytes)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use better_web_browser::renderer_protocol::BluetoothFilter;

    #[test]
    fn a_device_is_offered_once_its_parts_add_up() {
        let (seen, choices) = (Seen::default(), Choices::default());
        let wanted = Wanted {
            filters: vec![BluetoothFilter {
                services: vec!["heart".into()],
                name_prefix: Some("Band".into()),
                ..Default::default()
            }],
            exclusions: vec![],
            accept_all: false,
        };
        let labels = || -> Vec<String> {
            let list = choices.changed_since(u64::MAX).unwrap().1;
            list.into_iter().map(|(_, label)| label).collect()
        };
        note(&seen, &wanted, &choices, 1, |device| {
            device.services.insert("heart".into());
            Ok(())
        })
        .unwrap();
        assert!(labels().is_empty());
        note(&seen, &wanted, &choices, 1, |device| {
            device.name = Some("Band 7".into());
            Ok(())
        })
        .unwrap();
        assert_eq!(labels(), ["Band 7"]);
    }
}
