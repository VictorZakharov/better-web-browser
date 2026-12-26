//! Tells pages when one of their devices is plugged in or pulled out.

use super::super::{HardwareService, UsbListener};
use super::{connected, describe, identity};
use better_web_browser::renderer_protocol::DeviceEvent;
use futures_core::Stream;
use nusb::hotplug::HotplugEvent;
use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{Arc, Once};
use std::task::{Context, Poll, Wake, Waker};

struct Unpark(std::thread::Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Starts watching with the first page that uses USB. A computer where nobody does pays nothing.
pub(in super::super) fn watch(service: &HardwareService) {
    static STARTED: Once = Once::new();
    let service = service.clone();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("breeze-usb-watch".into())
            .spawn(move || run(&service));
    });
}

fn run(service: &HardwareService) {
    let Ok(mut events) = nusb::watch_devices() else {
        return;
    };
    // Windows only names what has gone by the number that it had.
    let mut places: HashMap<_, _> = connected()
        .iter()
        .map(|device| (device.id(), identity(device).instance))
        .collect();
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    loop {
        match Pin::new(&mut events).poll_next(&mut context) {
            Poll::Ready(Some(HotplugEvent::Connected(device))) => {
                places.insert(device.id(), identity(&device).instance);
                service.usb_connected(&device);
            }
            Poll::Ready(Some(HotplugEvent::Disconnected(id))) => {
                if let Some(instance) = places.remove(&id) {
                    service.usb_disconnected(&instance);
                }
            }
            Poll::Ready(None) => return,
            Poll::Pending => std::thread::park(),
        }
    }
}

impl HardwareService {
    fn usb_connected(&self, device: &nusb::DeviceInfo) {
        let identity = identity(device);
        let interested: Vec<_> = {
            let state = self.state();
            let handle = |listener: &UsbListener| {
                let grant = state.grants.find_usb(&listener.origin, &identity)?;
                Some((listener.reply.clone(), grant.handle))
            };
            state.usb_listeners.iter().filter_map(handle).collect()
        };
        for (reply, handle) in interested {
            reply.event(DeviceEvent::UsbConnected {
                device: Box::new(describe(device, handle, true)),
            });
        }
    }

    fn usb_disconnected(&self, instance: &str) {
        let interested: Vec<_> = {
            let mut state = self.state();
            let gone = state.grants.unplug(instance);
            state
                .connections
                .retain(|key, _| gone.iter().all(|grant| grant.handle != key.2));
            gone.iter()
                .flat_map(|grant| {
                    let origin = &grant.origin;
                    let listening = state
                        .usb_listeners
                        .iter()
                        .filter(move |listener| listener.origin == *origin);
                    listening.map(|listener| (listener.reply.clone(), grant.handle))
                })
                .collect()
        };
        for (reply, device) in interested {
            reply.event(DeviceEvent::UsbDisconnected { device });
        }
    }
}
