//! Bounded wire form of shared and service worker messages.

use crate::renderer_protocol::wire::{WireReader, WireWriter};
use crate::renderer_protocol::{
    DocumentId, MAX_WORKER_SERVICE_PAYLOAD_BYTES, ProtocolError, WorkerServiceRequest,
    WorkerServiceUpdate,
};

pub(super) fn encode_request(request: &WorkerServiceRequest) -> Result<Vec<u8>, ProtocolError> {
    request.validate()?;
    let mut writer = WireWriter::new();
    writer.u64(request.document.get());
    writer.u32(request.source);
    writer.u64(request.client.id);
    writer.bool(request.client.opaque);
    writer.string(&request.payload)?;
    Ok(writer.finish())
}

pub(super) fn decode_request(bytes: &[u8]) -> Result<WorkerServiceRequest, ProtocolError> {
    let mut reader = WireReader::new(bytes);
    let request = WorkerServiceRequest {
        document: DocumentId::new(reader.u64()?)?,
        source: reader.u32()?,
        client: crate::fetch::RequestClient {
            id: reader.u64()?,
            opaque: reader.bool()?,
        },
        payload: reader.string(MAX_WORKER_SERVICE_PAYLOAD_BYTES)?,
    };
    reader.finish()?;
    request.validate()?;
    Ok(request)
}

pub(super) fn encode_update(update: &WorkerServiceUpdate) -> Result<Vec<u8>, ProtocolError> {
    update.validate()?;
    let mut writer = WireWriter::new();
    writer.u64(update.document.get());
    writer.u32(update.target);
    writer.string(&update.payload)?;
    Ok(writer.finish())
}

pub(super) fn decode_update(bytes: &[u8]) -> Result<WorkerServiceUpdate, ProtocolError> {
    let mut reader = WireReader::new(bytes);
    let update = WorkerServiceUpdate {
        document: DocumentId::new(reader.u64()?)?,
        target: reader.u32()?,
        payload: reader.string(MAX_WORKER_SERVICE_PAYLOAD_BYTES)?,
    };
    reader.finish()?;
    update.validate()?;
    Ok(update)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_roundtrip_and_reject_truncation_and_missing_routes() {
        let request = WorkerServiceRequest {
            document: DocumentId::new(4).unwrap(),
            source: 7,
            client: crate::fetch::RequestClient {
                id: 9,
                opaque: false,
            },
            payload: r#"{"type":"attach"}"#.into(),
        };
        let mut bytes = encode_request(&request).unwrap();
        assert_eq!(decode_request(&bytes).unwrap(), request);
        bytes.pop();
        assert!(decode_request(&bytes).is_err());
        let update = WorkerServiceUpdate {
            document: request.document,
            target: crate::renderer_protocol::WORKER_THREAD_TARGET | 3,
            payload: "{}".into(),
        };
        assert_eq!(
            decode_update(&encode_update(&update).unwrap()).unwrap(),
            update
        );
        assert!(
            encode_update(&WorkerServiceUpdate {
                target: 0,
                ..update
            })
            .is_err()
        );
    }
}
