//! Bounded Web Bluetooth and WebUSB IPC. What devices say never travels in diagnostics.

use crate::renderer_protocol::wire::{WireReader, WireWriter};
use crate::renderer_protocol::{
    DeviceRequest, DeviceUpdate, DocumentId, MAX_DEVICE_PAYLOAD_BYTES, ProtocolError,
};
use serde::{Serialize, de::DeserializeOwned};

pub(super) fn encode_request(request: &DeviceRequest) -> Result<Vec<u8>, ProtocolError> {
    request.validate()?;
    let mut writer = WireWriter::new();
    writer.u64(request.document.get());
    writer.u64(request.request_id);
    writer.u64(request.client.id);
    writer.bool(request.client.opaque);
    write_json(&mut writer, &request.action)?;
    Ok(writer.finish())
}

pub(super) fn decode_request(bytes: &[u8]) -> Result<DeviceRequest, ProtocolError> {
    let mut reader = WireReader::new(bytes);
    let request = DeviceRequest {
        document: DocumentId::new(reader.u64()?)?,
        request_id: reader.u64()?,
        client: crate::fetch::RequestClient {
            id: reader.u64()?,
            opaque: reader.bool()?,
        },
        action: read_json(&mut reader)?,
    };
    reader.finish()?;
    request.validate()?;
    Ok(request)
}

pub(super) fn encode_update(update: &DeviceUpdate) -> Result<Vec<u8>, ProtocolError> {
    update.validate()?;
    let mut writer = WireWriter::new();
    writer.u64(update.document.get());
    writer.u64(update.request_id);
    write_json(&mut writer, &update.reply)?;
    Ok(writer.finish())
}

pub(super) fn decode_update(bytes: &[u8]) -> Result<DeviceUpdate, ProtocolError> {
    let mut reader = WireReader::new(bytes);
    let update = DeviceUpdate {
        document: DocumentId::new(reader.u64()?)?,
        request_id: reader.u64()?,
        reply: read_json(&mut reader)?,
    };
    reader.finish()?;
    update.validate()?;
    Ok(update)
}

fn write_json(writer: &mut WireWriter, value: &impl Serialize) -> Result<(), ProtocolError> {
    let text = serde_json::to_string(value)
        .map_err(|_| ProtocolError::InvalidPayload("device contents"))?;
    if text.len() > MAX_DEVICE_PAYLOAD_BYTES {
        return Err(ProtocolError::InvalidPayload("device length"));
    }
    writer.string(&text)
}

fn read_json<T: DeserializeOwned>(reader: &mut WireReader) -> Result<T, ProtocolError> {
    let text = reader.string(MAX_DEVICE_PAYLOAD_BYTES)?;
    serde_json::from_str(&text).map_err(|_| ProtocolError::InvalidPayload("device contents"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer_protocol::{
        Base64Bytes, BluetoothAction, BluetoothFilter, BrowserMessage, DeviceAction,
        DeviceErrorName, DeviceEvent, DeviceReply, DeviceValue, FrameReader, FrameWriter,
        MAX_DEVICE_TRANSFER_BYTES, RendererMessage, RendererSessionId, UsbAction, UsbFilter,
        UsbStatus,
    };
    use std::io::Cursor;

    fn request(action: DeviceAction) -> DeviceRequest {
        DeviceRequest {
            document: DocumentId::new(7).unwrap(),
            request_id: 42,
            client: crate::fetch::RequestClient {
                id: 0,
                opaque: false,
            },
            action,
        }
    }

    fn transfer(bytes: usize) -> DeviceRequest {
        request(DeviceAction::Usb(UsbAction::TransferOut {
            device: 3,
            endpoint: 2,
            data: Base64Bytes(vec![9; bytes]),
        }))
    }

    #[test]
    fn requests_and_replies_cross_the_process_boundary() {
        let session = RendererSessionId::new(91).unwrap();
        // The largest transfer also has to fit its frame.
        let request = RendererMessage::DeviceRequest(transfer(MAX_DEVICE_TRANSFER_BYTES));
        let mut bytes = Vec::new();
        FrameWriter::new(&mut bytes, session)
            .send_renderer(&request)
            .unwrap();
        let mut reader = FrameReader::new(Cursor::new(bytes), session);
        assert_eq!(reader.read_renderer().unwrap(), request);

        for (request_id, reply) in [
            (1, DeviceReply::Value(DeviceValue::Done)),
            (
                2,
                DeviceReply::Value(DeviceValue::UsbIn {
                    status: UsbStatus::Babble,
                    data: Base64Bytes(vec![1; MAX_DEVICE_TRANSFER_BYTES]),
                }),
            ),
            (
                3,
                DeviceReply::Error {
                    name: DeviceErrorName::Network,
                    message: "gone".into(),
                },
            ),
            (
                0,
                DeviceReply::Event(DeviceEvent::BluetoothDisconnected { device: 3 }),
            ),
        ] {
            let update = BrowserMessage::DeviceUpdate(DeviceUpdate {
                document: DocumentId::new(7).unwrap(),
                request_id,
                reply,
            });
            let mut bytes = Vec::new();
            FrameWriter::new(&mut bytes, session)
                .send_browser(&update)
                .unwrap();
            let mut reader = FrameReader::new(Cursor::new(bytes), session);
            assert_eq!(reader.read_browser().unwrap(), update);
        }
    }

    #[test]
    fn unbounded_or_malformed_requests_are_rejected() {
        assert!(encode_request(&transfer(MAX_DEVICE_TRANSFER_BYTES + 1)).is_err());
        let choose = |filters: Vec<BluetoothFilter>, accept_all| {
            request(DeviceAction::Bluetooth(BluetoothAction::RequestDevice {
                filters,
                exclusions: Vec::new(),
                accept_all,
                optional_services: Vec::new(),
            }))
        };
        assert!(encode_request(&choose(Vec::new(), true)).is_ok());
        assert!(encode_request(&choose(Vec::new(), false)).is_err());
        assert!(encode_request(&choose(vec![BluetoothFilter::default()], false)).is_err());
        let product_alone = UsbFilter {
            product_id: Some(1),
            ..Default::default()
        };
        assert!(
            encode_request(&request(DeviceAction::Usb(UsbAction::RequestDevice {
                filters: vec![product_alone],
                exclusions: Vec::new(),
            })))
            .is_err()
        );
        let mut truncated = encode_request(&transfer(1)).unwrap();
        truncated.pop();
        assert!(decode_request(&truncated).is_err());
    }

    #[test]
    fn an_event_is_no_answer() {
        let update = |request_id, reply| DeviceUpdate {
            document: DocumentId::new(7).unwrap(),
            request_id,
            reply,
        };
        let event = DeviceReply::Event(DeviceEvent::UsbDisconnected { device: 1 });
        assert!(encode_update(&update(4, event)).is_err());
        assert!(encode_update(&update(0, DeviceReply::Value(DeviceValue::Done))).is_err());
    }
}
