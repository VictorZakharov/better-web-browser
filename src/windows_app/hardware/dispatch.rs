//! UI-thread admission of what documents ask of devices. The origin comes from the browser's own
//! record of the document, never from the renderer.

use super::chooser::{Choices, Closer, choose};
use super::grants::{Grant, Identity};
use super::reply::Reply;
use super::{
    Failure, HardwareService, Job, Outcome, UsbListener, blocklist, bluetooth, speech, usb,
};
use crate::windows_app::app_state::BrowserState;
use crate::windows_app::platform::{GetForegroundWindow, IsIconic, IsWindowVisible};
use crate::windows_app::tabs::TabId;
use better_web_browser::renderer_protocol::{
    BluetoothAction, DeviceAction, DeviceErrorName, DeviceRequest, DeviceValue, UsbAction,
};
use std::sync::mpsc;

impl BrowserState {
    pub(in crate::windows_app) fn handle_device_request(
        &mut self,
        tab_id: TabId,
        request: DeviceRequest,
    ) {
        if request.validate().is_err() {
            return;
        }
        let Some((sink, owner)) = self.tabs.get_mut(tab_id).and_then(|tab| {
            if !tab.navigation.owns_document(request.document) {
                return None;
            }
            let session = tab.renderer_session.as_ref()?;
            let owner = tab.renderer_fetches.resolve_client(
                request.document,
                &tab.reader_url,
                request.client,
            );
            Some((session.device_update_sink(request.document), owner))
        }) else {
            return;
        };
        let reply = Reply {
            sink,
            document: request.document,
            request_id: request.request_id,
        };
        // Permissions Policy cannot delegate devices to a frame yet, so frames are refused.
        let Some(owner) = owner.ok().filter(|owner| {
            request.client.id == 0
                && !request.client.opaque
                && owner.origin.is_potentially_trustworthy()
        }) else {
            return refuse(reply, "Access to the feature is disallowed here.");
        };
        let chooses = matches!(
            request.action,
            DeviceAction::Bluetooth(BluetoothAction::RequestDevice { .. })
                | DeviceAction::Usb(UsbAction::RequestDevice { .. })
        );
        if chooses && !self.may_choose_device(&reply, tab_id) {
            return refuse(
                reply,
                "Must be handling a user gesture to show a permission request.",
            );
        }
        let asking = Asking {
            service: self.app.hardware.clone(),
            tab: tab_id,
            origin: owner.origin.serialize(),
            window: self.window as usize,
            reply,
        };
        asking.start(request.action);
    }

    /// The window shows up over this one, so the page has to be the one in front.
    fn may_choose_device(&mut self, reply: &Reply, tab_id: TabId) -> bool {
        self.benchmark.is_none()
            && self.tabs.active_id() == tab_id
            && unsafe {
                IsWindowVisible(self.window) != 0
                    && IsIconic(self.window) == 0
                    && GetForegroundWindow() == self.window
            }
            && self.consume_transient_activation(tab_id, reply.document)
    }

    pub(in crate::windows_app) fn retire_hardware_for_tab(&self, tab_id: TabId) {
        self.app.hardware.retire_tab(tab_id);
    }

    pub(in crate::windows_app) fn retire_hardware_for_window(&self) {
        for tab in self.tabs.iter() {
            self.retire_hardware_for_tab(tab.id);
        }
    }
}

fn refuse(reply: Reply, message: &'static str) {
    reply.answer(Err(Failure::new(DeviceErrorName::Security, message)));
}

/// One admitted request.
struct Asking {
    service: HardwareService,
    tab: TabId,
    origin: String,
    window: usize,
    reply: Reply,
}

impl Asking {
    fn start(self, action: DeviceAction) {
        let action = match action {
            DeviceAction::Speech(action) => {
                return speech::handle(&self.service, self.tab, self.reply, action);
            }
            action => action,
        };
        if matches!(action, DeviceAction::Usb(_)) {
            self.listen_to_usb();
        }
        if let Some(handle) = action.device() {
            return self.use_device(handle, action);
        }
        // Even listing devices can take Windows a while.
        let reply = self.reply.clone();
        let spawned = std::thread::Builder::new()
            .name("breeze-hardware".into())
            .spawn(move || {
                let outcome = match action {
                    DeviceAction::Bluetooth(action) => self.bluetooth(action),
                    DeviceAction::Usb(action) => self.usb(action),
                    DeviceAction::Speech(_) => return,
                };
                self.reply.send(outcome);
            });
        if spawned.is_err() {
            reply.answer(Err(Failure::network("The browser is out of resources")));
        }
    }

    fn listen_to_usb(&self) {
        usb::watch(&self.service);
        let listeners = &mut self.service.state().usb_listeners;
        let known = listeners.iter().any(|listener| {
            listener.tab == self.tab && listener.reply.document == self.reply.document
        });
        if !known {
            // The document that the tab showed before is gone.
            listeners.retain(|listener| listener.tab != self.tab);
            listeners.push(UsbListener {
                tab: self.tab,
                origin: self.origin.clone(),
                reply: self.reply.clone(),
            });
        }
    }

    fn use_device(self, handle: u64, action: DeviceAction) {
        let mut state = self.service.state();
        let grant = state.grants.find(&self.origin, handle).cloned();
        let key = (self.tab, self.reply.document, handle);
        let grant = match (grant, &action) {
            (Some(grant), _) if speaks(&grant, &action) => grant,
            // Closing what has gone is no error.
            (
                None,
                DeviceAction::Usb(UsbAction::Close { .. } | UsbAction::Forget { .. })
                | DeviceAction::Bluetooth(
                    BluetoothAction::Disconnect { .. } | BluetoothAction::Forget { .. },
                ),
            ) => return self.reply.answer(Ok(DeviceValue::Done)),
            _ => {
                return self.reply.answer(Err(Failure::new(
                    DeviceErrorName::NotFound,
                    "The device was disconnected or its use was given up.",
                )));
            }
        };
        if matches!(
            action,
            DeviceAction::Bluetooth(BluetoothAction::Forget { .. })
                | DeviceAction::Usb(UsbAction::Forget { .. })
        ) {
            state.grants.forget(&self.origin, handle);
            state.connections.retain(|(_, _, used), _| *used != handle);
            return self.reply.answer(Ok(DeviceValue::Done));
        }
        let job = match action {
            DeviceAction::Bluetooth(action) => {
                Job::Bluetooth(action, grant.services.clone(), self.reply.clone())
            }
            DeviceAction::Usb(action) => Job::Usb(action, self.reply.clone()),
            DeviceAction::Speech(_) => return,
        };
        let connection = match state.connections.get(&key) {
            Some(connection) => connection.clone(),
            None => match connect(grant, self.reply.clone()) {
                Ok(connection) => {
                    state.connections.insert(key, connection.clone());
                    connection
                }
                Err(failure) => return self.reply.answer(Err(failure)),
            },
        };
        if connection.send(job).is_err() {
            state.connections.remove(&key);
            self.reply
                .answer(Err(Failure::network("The connection to the device failed")));
        }
    }

    fn bluetooth(&self, action: BluetoothAction) -> Outcome {
        match action {
            BluetoothAction::Availability => bluetooth::availability(),
            BluetoothAction::Devices => {
                let state = self.service.state();
                let devices = state
                    .grants
                    .of(&self.origin)
                    .filter(|grant| matches!(grant.identity, Identity::Bluetooth(_)));
                Ok(DeviceValue::BluetoothDevices(
                    devices.map(Grant::bluetooth_info).collect(),
                ))
            }
            BluetoothAction::RequestDevice {
                filters,
                exclusions,
                accept_all,
                optional_services,
            } => {
                let named = || {
                    filters
                        .iter()
                        .chain(&exclusions)
                        .flat_map(|filter| &filter.services)
                };
                if named().any(|uuid| blocklist::blocks_attribute(uuid)) {
                    return Err(Failure::new(
                        DeviceErrorName::Security,
                        "requestDevice() called with a filter containing a blocklisted UUID.",
                    ));
                }
                let services: Vec<String> = filters
                    .iter()
                    .flat_map(|filter| filter.services.clone())
                    .chain(optional_services)
                    .filter(|uuid| !blocklist::blocks_attribute(uuid))
                    .collect();
                let wanted = bluetooth::Wanted {
                    filters,
                    exclusions,
                    accept_all,
                };
                self.choose_bluetooth(wanted, services)
            }
            _ => Err(Failure::network("Not a request without a device")),
        }
    }

    fn choose_bluetooth(&self, wanted: bluetooth::Wanted, services: Vec<String>) -> Outcome {
        let not_found = |message: &str| Failure::new(DeviceErrorName::NotFound, message);
        if !bluetooth::is_available() {
            return Err(not_found("Bluetooth adapter not available."));
        }
        let choices = Choices::default();
        let scan = bluetooth::Scan::start(wanted, choices.clone())
            .map_err(|_| not_found("Bluetooth adapter not available."))?;
        let chosen = self.show_chooser("a Bluetooth device", choices)?;
        let address =
            chosen.ok_or_else(|| not_found("User cancelled the requestDevice() chooser."))?;
        let grant = self.service.state().grants.allow(
            &self.origin,
            Identity::Bluetooth(address),
            scan.name(address),
            services,
        );
        Ok(DeviceValue::BluetoothDevices(vec![grant.bluetooth_info()]))
    }

    fn usb(&self, action: UsbAction) -> Outcome {
        match action {
            UsbAction::Devices => {
                let mut allowed = Vec::new();
                if self
                    .service
                    .state()
                    .grants
                    .of(&self.origin)
                    .next()
                    .is_some()
                {
                    for device in usb::connected() {
                        let identity = usb::identity(&device);
                        let state = self.service.state();
                        let grant = state.grants.find_usb(&self.origin, &identity);
                        if let Some(handle) = grant.map(|grant| grant.handle) {
                            drop(state);
                            allowed.push(usb::describe(&device, handle, true));
                        }
                    }
                }
                Ok(DeviceValue::UsbDevices(allowed))
            }
            UsbAction::RequestDevice {
                filters,
                exclusions,
            } => {
                let (choices, lister) = (Choices::default(), usb::Lister::default());
                let stop = Closer::default();
                let chosen = std::thread::scope(|scope| {
                    scope.spawn(|| lister.run(&filters, &exclusions, &choices, &stop));
                    let chosen = self.show_chooser("a USB device", choices.clone());
                    stop.close();
                    chosen
                })?;
                let device = chosen.and_then(|key| lister.device(key)).ok_or_else(|| {
                    Failure::new(DeviceErrorName::NotFound, "No device selected.")
                })?;
                let grant = self.service.state().grants.allow(
                    &self.origin,
                    Identity::Usb(usb::identity(&device)),
                    None,
                    [],
                );
                Ok(DeviceValue::UsbDevices(vec![usb::describe(
                    &device,
                    grant.handle,
                    true,
                )]))
            }
            _ => Err(Failure::network("Not a request without a device")),
        }
    }

    /// Waits for the user's choice. There is one such window at a time, for all pages.
    fn show_chooser(&self, what: &str, choices: Choices) -> Result<Option<u64>, Failure> {
        let closer = Closer::default();
        {
            let mut state = self.service.state();
            if state.chooser.is_some() {
                return Err(Failure::new(
                    DeviceErrorName::NotAllowed,
                    "Another page is letting the user choose a device.",
                ));
            }
            state.chooser = Some((self.tab, closer.clone()));
        }
        let question = format!("{} wants to connect to {what}", displayed(&self.origin));
        let chosen = choose(self.window, &question, choices, closer.clone());
        self.service.state().chooser = None;
        // The page may have gone in the very moment of the choice.
        Ok(chosen.filter(|_| !closer.is_closed()))
    }
}

/// A long address keeps its end, which says whose site it is.
fn displayed(origin: &str) -> String {
    const MAX_CHARACTERS: usize = 64;
    let excess = origin.chars().count().saturating_sub(MAX_CHARACTERS);
    match excess {
        0 => origin.into(),
        _ => format!(
            "\u{2026}{}",
            origin.chars().skip(excess).collect::<String>()
        ),
    }
}

/// Whether the request is in the language of the device.
fn speaks(grant: &Grant, action: &DeviceAction) -> bool {
    matches!(
        (&grant.identity, action),
        (Identity::Bluetooth(_), DeviceAction::Bluetooth(_))
            | (Identity::Usb(_), DeviceAction::Usb(_))
    )
}

/// The thread that serves one document's use of one device, in the order of its requests.
fn connect(grant: Grant, events: Reply) -> Result<mpsc::Sender<Job>, Failure> {
    let (sender, jobs) = mpsc::channel();
    std::thread::Builder::new()
        .name("breeze-device".into())
        .spawn(move || match grant.identity {
            Identity::Bluetooth(address) => {
                let mut session = bluetooth::Session::new(grant.handle, address, events);
                for job in jobs {
                    if let Job::Bluetooth(action, services, reply) = job {
                        reply.send(session.run(action, &services));
                    }
                }
            }
            Identity::Usb(identity) => {
                let mut session = usb::Session::new(identity);
                for job in jobs {
                    if let Job::Usb(action, reply) = job {
                        session.serve(action, reply);
                    }
                }
            }
        })
        .map_err(|_| Failure::network("The browser is out of resources"))?;
    Ok(sender)
}

#[cfg(test)]
mod tests {
    use super::displayed;

    #[test]
    fn a_long_address_cannot_hide_whose_site_it_is() {
        assert_eq!(displayed("https://example.test"), "https://example.test");
        let long = format!("https://bank.test.{}.evil.test", "a".repeat(60));
        let shown = displayed(&long);
        assert!(shown.starts_with('\u{2026}') && shown.ends_with(".evil.test"));
        assert!(!shown.contains("bank"));
    }
}
