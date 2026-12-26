//! Web Bluetooth and WebUSB across the renderer boundary; the tests play the browser's side.
//! No test looks for a device, opens one or shows the window in which the user chooses.

use super::support::*;
use better_web_browser::engine::DisplayItem;
use better_web_browser::renderer_process::{DeviceUpdateSink, RendererEvent};
use better_web_browser::renderer_protocol::{
    Base64Bytes, BluetoothAction, BluetoothAttribute, BluetoothDeviceInfo, DeviceAction,
    DeviceEvent, DeviceReply, DeviceRequest, DeviceUpdate, DeviceValue, DocumentId,
};
use std::time::{Duration, Instant};

#[test]
fn a_device_that_talks_fast_loses_nothing_and_harms_nobody() {
    const VALUES: u32 = 2000;
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut session = RendererSession::launch(options()).expect("launch hidden renderer");
    let document = DocumentId::new(870).unwrap();
    let html = br#"<!doctype html><p>pending</p><script>
        (async () => {
            const [device] = await navigator.bluetooth.getDevices();
            const server = await device.gatt.connect();
            const service = await server.getPrimaryService('heart_rate');
            const rate = await service.getCharacteristic('heart_rate_measurement');
            let next = 0;
            rate.oncharacteristicvaluechanged = () => {
                if (rate.value.getUint32(0, true) !== next++)
                    document.querySelector('p').textContent = 'out of order';
                else if (next === 2000)
                    document.querySelector('p').textContent = 'all ' + device.name;
            };
            await rate.startNotifications();
        })().catch(error => document.querySelector('p').textContent = error.stack);
    </script>"#
        .to_vec();
    let mut start = document_start(document, html.len());
    start.url = "https://example.com/".into();
    session
        .load_document(start, empty_document_state(), html)
        .unwrap();
    let attribute = |handle, short, properties| {
        DeviceValue::Attributes(vec![BluetoothAttribute {
            handle,
            uuid: format!("0000{short}-0000-1000-8000-00805f9b34fb"),
            properties,
        }])
    };
    let sink = session.device_update_sink(document);
    for value in [
        DeviceValue::BluetoothDevices(vec![BluetoothDeviceInfo {
            handle: 7,
            id: "opaque".into(),
            name: Some("Band".into()),
        }]),
        DeviceValue::Done,
        attribute(20, "180d", 0),
        attribute(21, "2a37", 16),
        DeviceValue::Done,
    ] {
        let request = wait_for_request(&session, document);
        deliver(
            &sink,
            document,
            request.request_id,
            DeviceReply::Value(value),
        );
    }
    let sender = std::thread::spawn(move || {
        for number in 0..VALUES {
            deliver(
                &sink,
                document,
                0,
                DeviceReply::Event(DeviceEvent::BluetoothValue {
                    device: 7,
                    characteristic: 21,
                    value: Base64Bytes(number.to_le_bytes().to_vec()),
                }),
            );
        }
    });
    wait_for_text(&session, document, "all Band");
    sender.join().unwrap();
    session.shutdown().unwrap();
}

/// Waits for room, as the browser's own threads do.
fn deliver(sink: &DeviceUpdateSink, document: DocumentId, request_id: u64, reply: DeviceReply) {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut update = DeviceUpdate {
        document,
        request_id,
        reply,
    };
    while let Err(returned) = sink.try_send(update) {
        assert!(Instant::now() < deadline, "the mailbox stays full");
        update = returned.expect("the renderer is there");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn wait_for_request(session: &RendererSession, document: DocumentId) -> DeviceRequest {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline, "no device request");
        match session.wait_for_event(Duration::from_secs(3)).unwrap() {
            RendererEvent::DeviceRequest(request) if request.document == document => {
                assert!(matches!(
                    request.action,
                    DeviceAction::Bluetooth(
                        BluetoothAction::Devices
                            | BluetoothAction::Connect { device: 7 }
                            | BluetoothAction::Services { device: 7, .. }
                            | BluetoothAction::Characteristics { service: 20, .. }
                            | BluetoothAction::Notifications {
                                characteristic: 21,
                                on: true,
                                ..
                            }
                    )
                ));
                return request;
            }
            event => check(event),
        }
    }
}

fn wait_for_text(session: &RendererSession, document: DocumentId, expected: &str) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < deadline, "{expected} was not rendered");
        match session.wait_for_event(Duration::from_secs(3)).unwrap() {
            RendererEvent::Presentation(presentation) if presentation.document == document => {
                let items = presentation.layout.items.iter();
                let text: String = items
                    .filter_map(|item| match item {
                        DisplayItem::Text { text, .. } => Some(&**text),
                        _ => None,
                    })
                    .collect();
                if text.contains(expected) {
                    return;
                }
                assert!(text.is_empty() || text.contains("pending"), "{text}");
            }
            event => check(event),
        }
    }
}

fn check(event: RendererEvent) {
    match event {
        RendererEvent::Presentation(_) | RendererEvent::Diagnostic { .. } => {}
        RendererEvent::RuntimeUpdate(update) => assert!(
            update.runtime.errors.is_empty(),
            "{:?}",
            update.runtime.errors
        ),
        event => panic!("unexpected renderer event: {event:?}"),
    }
}
