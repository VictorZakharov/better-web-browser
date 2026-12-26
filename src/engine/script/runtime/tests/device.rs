use super::*;
use crate::renderer_protocol::{
    Base64Bytes, BluetoothAction, BluetoothAttribute, BluetoothDeviceInfo, DeviceAction,
    DeviceErrorName, DeviceEvent, DeviceReply, DeviceUpdate, DeviceValue, DocumentId, UsbAction,
    UsbAlternate, UsbConfiguration, UsbDeviceInfo, UsbEndpoint, UsbEndpointKind, UsbInterface,
    UsbRecipient, UsbRequestType, UsbStatus,
};

/// A page and the browser's side of its devices, which the test plays.
pub(super) struct Page {
    pub(super) runtime: ScriptRuntime,
    body: dom::NodeRef,
    pub(super) actions: std::collections::VecDeque<crate::engine::ScriptDeviceAction>,
    /// What the page asked of cameras and microphones, and which capture the test granted.
    pub(super) captures: Vec<crate::engine::script::ScriptMediaDeviceAction>,
    pub(super) capture_id: u64,
}

/// Runs `script` inside an async function, whose failure `data-error` shows.
pub(super) fn page(url: &str, script: &str) -> Page {
    let dom = dom::parse_with_scripting(
        &format!(
            r#"<body><script>
            const show = (name, value) => document.body.setAttribute('data-' + name, String(value));
            const failure = async promise => {{
                try {{ await promise; return 'none'; }} catch (error) {{ return error.name; }}
            }};
            (async () => {{ {script} }})().catch(error => show('error', error.stack));
            </script></body>"#
        ),
        true,
    );
    let mut runtime = ScriptRuntime::new(dom.document.clone(), url);
    let initial = runtime.execute_initial(&script_inputs(&dom));
    assert!(initial.errors.is_empty(), "{:?}", initial.errors);
    Page {
        runtime,
        body: dom.elements_named("body").next().unwrap(),
        actions: initial.device_actions.into(),
        captures: initial.media_device_actions,
        capture_id: 0,
    }
}

impl Page {
    fn deliver(&mut self, request_id: u64, reply: DeviceReply) {
        let outcome = self.runtime.deliver_device_update(DeviceUpdate {
            document: DocumentId::new(1).unwrap(),
            request_id,
            reply,
        });
        self.absorb(outcome);
    }

    pub(super) fn absorb(&mut self, outcome: crate::engine::script::ScriptOutcome) {
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        self.actions.extend(outcome.device_actions);
        self.captures.extend(outcome.media_device_actions);
        assert_eq!(self.shown("error"), None);
    }

    /// Answers the oldest open request and returns what it was.
    pub(super) fn answer(&mut self, value: DeviceValue) -> DeviceAction {
        let request = self.actions.pop_front().expect("a device request");
        self.deliver(request.request_id, DeviceReply::Value(value));
        request.action
    }

    pub(super) fn refuse(&mut self, name: DeviceErrorName) {
        let request = self.actions.pop_front().expect("a device request");
        let message = "refused".into();
        self.deliver(request.request_id, DeviceReply::Error { name, message });
    }

    pub(super) fn event(&mut self, event: DeviceEvent) {
        self.deliver(0, DeviceReply::Event(event));
    }

    pub(super) fn shown(&self, name: &str) -> Option<String> {
        self.body.attr(&format!("data-{name}"))
    }
}

fn bluetooth(action: DeviceAction) -> BluetoothAction {
    match action {
        DeviceAction::Bluetooth(action) => action,
        action => panic!("{action:?}"),
    }
}

fn usb(action: DeviceAction) -> UsbAction {
    match action {
        DeviceAction::Usb(action) => action,
        action => panic!("{action:?}"),
    }
}

fn band() -> DeviceValue {
    DeviceValue::BluetoothDevices(vec![BluetoothDeviceInfo {
        handle: 7,
        id: "opaque".into(),
        name: Some("Band".into()),
    }])
}

fn attribute(handle: u64, short: &str, properties: u32) -> DeviceValue {
    DeviceValue::Attributes(vec![BluetoothAttribute {
        handle,
        uuid: format!("0000{short}-0000-1000-8000-00805f9b34fb"),
        properties,
    }])
}

#[test]
fn a_heart_rate_monitor_can_be_found_read_and_followed() {
    let mut page = page(
        "https://example.com/",
        r#"
        show('hook', typeof __receiveDeviceUpdate + typeof __devices + typeof __bluetoothUuids);
        const device = await navigator.bluetooth.requestDevice({
            filters: [{services: ['heart_rate'], namePrefix: 'Ba'}],
            optionalServices: [0x180f]
        });
        device.ongattserverdisconnected = event => show('lost', event.target.gatt.connected);
        show('device', [device.name, device.id, device.gatt.connected]);
        show('early', await failure(device.gatt.getPrimaryService('heart_rate')));
        const server = await device.gatt.connect();
        const service = await server.getPrimaryService('heart_rate');
        const rate = await service.getCharacteristic('heart_rate_measurement');
        show('rate', [server.connected, rate.uuid.slice(4, 8), rate.properties.notify,
            rate.properties.write, rate.service === service, rate.value]);
        rate.addEventListener('characteristicvaluechanged', event =>
            show('beat', [event.isTrusted, event.target.value.getUint8(1)]));
        await rate.startNotifications();
        await rate.writeValueWithResponse(new Uint8Array([1, 2, 3]).subarray(1));
        show('written', rate.value.byteLength);
        show('long', await failure(rate.writeValue(new Uint8Array(513))));"#,
    );
    assert_eq!(
        page.shown("hook").as_deref(),
        Some("undefinedundefinedundefined")
    );
    let BluetoothAction::RequestDevice {
        filters,
        accept_all: false,
        optional_services,
        ..
    } = bluetooth(page.answer(band()))
    else {
        panic!("not a choice");
    };
    assert_eq!(
        filters[0].services,
        ["0000180d-0000-1000-8000-00805f9b34fb"]
    );
    assert_eq!(filters[0].name_prefix.as_deref(), Some("Ba"));
    assert_eq!(optional_services, ["0000180f-0000-1000-8000-00805f9b34fb"]);
    assert_eq!(page.shown("device").as_deref(), Some("Band,opaque,false"));
    assert_eq!(page.shown("early").as_deref(), Some("NetworkError"));
    assert_eq!(
        bluetooth(page.answer(DeviceValue::Done)),
        BluetoothAction::Connect { device: 7 }
    );
    page.answer(attribute(20, "180d", 0));
    page.answer(attribute(21, "2a37", 0b1_0000));
    assert_eq!(
        page.shown("rate").as_deref(),
        Some("true,2a37,true,false,true,")
    );
    // The first value may overtake the confirmation.
    page.event(DeviceEvent::BluetoothValue {
        device: 7,
        characteristic: 21,
        value: Base64Bytes(vec![0, 72]),
    });
    assert_eq!(page.shown("beat").as_deref(), Some("true,72"));
    page.answer(DeviceValue::Done);
    assert_eq!(
        bluetooth(page.answer(DeviceValue::Done)),
        BluetoothAction::Write {
            device: 7,
            attribute: 21,
            value: Base64Bytes(vec![2, 3]),
            response: Some(true),
        }
    );
    assert_eq!(page.shown("written").as_deref(), Some("2"));
    assert_eq!(
        page.shown("long").as_deref(),
        Some("InvalidModificationError")
    );
    page.event(DeviceEvent::BluetoothDisconnected { device: 7 });
    assert_eq!(page.shown("lost").as_deref(), Some("false"));
}

#[test]
fn what_an_earlier_connection_found_stays_invalid() {
    let mut page = page(
        "https://example.com/",
        r#"
        const [device] = await navigator.bluetooth.getDevices();
        device.addEventListener('gattserverdisconnected', () => show('lost', true));
        const server = await device.gatt.connect();
        const [service] = await server.getPrimaryServices();
        server.disconnect();
        show('gone', await failure(service.getCharacteristics()));
        await server.connect();
        show('older', await failure(service.getCharacteristics()));"#,
    );
    page.answer(band());
    page.answer(DeviceValue::Done);
    page.answer(attribute(20, "180d", 0));
    assert_eq!(page.shown("lost").as_deref(), Some("true"));
    assert_eq!(page.shown("gone").as_deref(), Some("NetworkError"));
    assert_eq!(
        bluetooth(page.answer(DeviceValue::Done)),
        BluetoothAction::Disconnect { device: 7 }
    );
    page.answer(DeviceValue::Done);
    assert_eq!(page.shown("older").as_deref(), Some("InvalidStateError"));
    assert!(page.actions.is_empty());
}

#[test]
fn two_devices_with_the_same_numbers_keep_their_values_apart() {
    let mut page = page(
        "https://example.com/",
        r#"
        const devices = await navigator.bluetooth.getDevices();
        for (const device of devices) {
            const server = await device.gatt.connect();
            const service = await server.getPrimaryService('heart_rate');
            const rate = await service.getCharacteristic('heart_rate_measurement');
            rate.oncharacteristicvaluechanged = () => show(device.id, rate.value.getUint8(0));
            await rate.startNotifications();
        }"#,
    );
    let device = |handle, id: &str| BluetoothDeviceInfo {
        handle,
        id: id.into(),
        name: None,
    };
    page.answer(DeviceValue::BluetoothDevices(vec![
        device(7, "first"),
        device(8, "second"),
    ]));
    for _ in 0..2 {
        page.answer(DeviceValue::Done);
        page.answer(attribute(1, "180d", 0));
        page.answer(attribute(2, "2a37", 16));
        page.answer(DeviceValue::Done);
    }
    for (device, value) in [(7, 70), (8, 80)] {
        page.event(DeviceEvent::BluetoothValue {
            device,
            characteristic: 2,
            value: Base64Bytes(vec![value]),
        });
    }
    assert_eq!(page.shown("first").as_deref(), Some("70"));
    assert_eq!(page.shown("second").as_deref(), Some("80"));
}

#[test]
fn a_page_can_give_up_on_a_connection() {
    let mut page = page(
        "https://example.com/",
        r#"
        const [device] = await navigator.bluetooth.getDevices();
        const connecting = failure(device.gatt.connect());
        device.gatt.disconnect();
        show('given-up', [await connecting, device.gatt.connected]);"#,
    );
    page.answer(band());
    page.answer(DeviceValue::Done);
    assert_eq!(page.shown("given-up").as_deref(), Some("AbortError,false"));
    assert_eq!(
        bluetooth(page.answer(DeviceValue::Done)),
        BluetoothAction::Disconnect { device: 7 }
    );
}

#[test]
fn bluetooth_options_are_checked_before_the_user_is_asked() {
    let page = page(
        "https://example.com/",
        r#"
        const ask = options => failure(navigator.bluetooth.requestDevice(options));
        show('wrong', await Promise.all([
            ask(), ask({}), ask({filters: []}), ask({filters: [{}]}),
            ask({filters: [{services: []}]}), ask({filters: [{services: ['no_such_service']}]}),
            ask({filters: [{name: 'a'}], acceptAllDevices: true}),
            ask({acceptAllDevices: true, exclusionFilters: [{name: 'a'}]}),
            ask({filters: [{namePrefix: ''}]}),
            ask({filters: [{manufacturerData: [{companyIdentifier: 1,
                dataPrefix: new Uint8Array(2), mask: new Uint8Array(1)}]}]})
        ]));
        show('names', [BluetoothUUID.canonicalUUID(0x2902), BluetoothUUID.getService('battery_service'),
            BluetoothUUID.getDescriptor('gatt.client_characteristic_configuration')]);
        show('closed', await failure((async () => new BluetoothDevice())()));"#,
    );
    assert_eq!(page.shown("error"), None);
    assert_eq!(page.shown("wrong").unwrap(), ["TypeError"; 10].join(","));
    let long = |short| format!("0000{short}-0000-1000-8000-00805f9b34fb");
    assert_eq!(
        page.shown("names").unwrap(),
        [long("2902"), long("180f"), long("2902")].join(",")
    );
    assert_eq!(page.shown("closed").as_deref(), Some("TypeError"));
    assert!(page.actions.is_empty());
}

fn board(handle: u64) -> UsbDeviceInfo {
    let endpoint = |number, input| UsbEndpoint {
        number,
        input,
        kind: UsbEndpointKind::Bulk,
        packet_size: 64,
    };
    let alternate = |setting, endpoints| UsbAlternate {
        setting,
        class: 0xff,
        subclass: 0,
        protocol: 0,
        name: None,
        endpoints,
    };
    UsbDeviceInfo {
        handle,
        usb_version: 0x0210,
        device_version: 0x1234,
        class: 0,
        subclass: 0,
        protocol: 0,
        vendor_id: 0x2341,
        product_id: 0x8036,
        manufacturer_name: None,
        product_name: Some("Board".into()),
        serial_number: Some("S1".into()),
        active: Some(1),
        configurations: vec![UsbConfiguration {
            value: 1,
            name: Some("Main".into()),
            interfaces: vec![UsbInterface {
                number: 2,
                alternates: vec![
                    alternate(0, vec![]),
                    alternate(1, vec![endpoint(4, false), endpoint(5, true)]),
                ],
            }],
        }],
    }
}

#[test]
fn a_usb_device_can_be_opened_claimed_and_talked_to() {
    let mut page = page(
        "https://example.com/",
        r#"
        const device = await navigator.usb.requestDevice({filters: [{vendorId: 0x2341}]});
        const [face] = device.configuration.interfaces;
        show('device', [device.productName, device.manufacturerName, device.usbVersionMajor,
            device.usbVersionMinor, device.deviceVersionMajor, device.deviceVersionSubminor,
            device.opened, face.claimed, face.alternate.endpoints.length]);
        show('closed', await failure(device.transferIn(5, 64)));
        const opening = device.open();
        show('busy', await failure(device.claimInterface(2)));
        await opening;
        await device.claimInterface(2);
        await device.selectAlternateInterface(2, 1);
        const [out, input] = face.alternate.endpoints;
        show('claimed', [device.opened, face.claimed, out.direction, out.type, input.packetSize]);
        // A read may wait while a write goes through.
        const reading = device.transferIn(5, 64);
        const sent = await device.transferOut(4, new Uint8Array([1, 2]));
        show('sent', [sent.status, sent.bytesWritten]);
        const result = await reading;
        show('read', [result.status, result.data.getUint8(0), result.data.byteLength]);
        await device.controlTransferOut({requestType: 'class', recipient: 'interface',
            request: 0x22, value: 1, index: 2});
        show('rhythm', await failure(device.isochronousTransferIn(5, [8])));
        show('range', await failure(device.transferIn(16, 8)));
        await device.close();
        show('end', [device.opened, face.claimed]);"#,
    );
    let UsbAction::RequestDevice { filters, .. } =
        usb(page.answer(DeviceValue::UsbDevices(vec![board(3)])))
    else {
        panic!("not a choice");
    };
    assert_eq!(filters[0].vendor_id, Some(0x2341));
    assert_eq!(
        page.shown("device").as_deref(),
        Some("Board,,2,1,12,4,false,false,0")
    );
    assert_eq!(page.shown("closed").as_deref(), Some("InvalidStateError"));
    assert_eq!(page.shown("busy").as_deref(), Some("InvalidStateError"));
    for _ in 0..3 {
        page.answer(DeviceValue::Done);
    }
    assert_eq!(
        page.shown("claimed").as_deref(),
        Some("true,true,out,bulk,64")
    );
    let reading = page.actions.pop_front().unwrap();
    assert!(matches!(
        reading.action,
        DeviceAction::Usb(UsbAction::TransferIn {
            device: 3,
            endpoint: 5,
            length: 64
        })
    ));
    let written = DeviceValue::UsbOut {
        status: UsbStatus::Ok,
        written: 2,
    };
    page.answer(written.clone());
    assert_eq!(page.shown("sent").as_deref(), Some("ok,2"));
    assert_eq!(page.shown("read"), None);
    page.deliver(
        reading.request_id,
        DeviceReply::Value(DeviceValue::UsbIn {
            status: UsbStatus::Stall,
            data: Base64Bytes(vec![250, 0, 255]),
        }),
    );
    assert_eq!(page.shown("read").as_deref(), Some("stall,250,3"));
    let UsbAction::ControlOut { setup, data, .. } = usb(page.answer(written)) else {
        panic!("not a control transfer");
    };
    assert_eq!(setup.request_type, UsbRequestType::Class);
    assert_eq!(setup.recipient, UsbRecipient::Interface);
    assert_eq!((setup.request, setup.value, setup.index), (0x22, 1, 2));
    assert!(data.0.is_empty());
    assert_eq!(page.shown("rhythm").as_deref(), Some("NotSupportedError"));
    assert_eq!(page.shown("range").as_deref(), Some("IndexSizeError"));
    page.answer(DeviceValue::Done);
    assert_eq!(page.shown("end").as_deref(), Some("false,false"));
}

#[test]
fn pages_hear_of_their_usb_devices_coming_and_going() {
    let mut page = page(
        "https://example.com/",
        r#"
        let first;
        navigator.usb.onconnect = event => {
            first = event.device;
            show('connect', [event.isTrusted, first.productName]);
        };
        navigator.usb.addEventListener('disconnect', async event => {
            show('disconnect', event.device === first);
            show('gone', await failure(first.open()));
        });
        show('devices', (await navigator.usb.getDevices()).length);
        show('refused', await failure(navigator.usb.requestDevice({filters: []})));
        show('wrong', await failure(navigator.usb.requestDevice({filters: [{productId: 1}]})));"#,
    );
    page.answer(DeviceValue::UsbDevices(Vec::new()));
    page.refuse(DeviceErrorName::NotFound);
    assert_eq!(page.shown("devices").as_deref(), Some("0"));
    assert_eq!(page.shown("refused").as_deref(), Some("NotFoundError"));
    assert_eq!(page.shown("wrong").as_deref(), Some("TypeError"));
    page.event(DeviceEvent::UsbConnected {
        device: Box::new(board(3)),
    });
    assert_eq!(page.shown("connect").as_deref(), Some("true,Board"));
    page.event(DeviceEvent::UsbDisconnected { device: 3 });
    assert_eq!(page.shown("disconnect").as_deref(), Some("true"));
    assert_eq!(page.shown("gone").as_deref(), Some("NotFoundError"));
    assert!(page.actions.is_empty());
}

#[test]
fn insecure_pages_have_no_device_interfaces() {
    let page = page(
        "http://example.com/",
        r#"show('has', ['bluetooth' in navigator, 'usb' in navigator, 'BluetoothDevice' in window,
            'USBDevice' in window, 'BluetoothUUID' in window]);"#,
    );
    assert_eq!(
        page.shown("has").as_deref(),
        Some("false,false,false,false,false")
    );
}
