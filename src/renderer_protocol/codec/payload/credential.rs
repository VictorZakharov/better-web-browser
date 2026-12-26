//! Bounded Web Authentication IPC. Credential contents never travel in diagnostics.

use crate::renderer_protocol::wire::{WireReader, WireWriter};
use crate::renderer_protocol::{
    CredentialRequest, CredentialUpdate, DocumentId, MAX_CREDENTIAL_PAYLOAD_BYTES, ProtocolError,
};
use serde::{Serialize, de::DeserializeOwned};

pub(super) fn encode_request(request: &CredentialRequest) -> Result<Vec<u8>, ProtocolError> {
    request.validate()?;
    let mut writer = WireWriter::new();
    writer.u64(request.document.get());
    writer.u64(request.request_id);
    writer.u64(request.client.id);
    writer.bool(request.client.opaque);
    write_json(&mut writer, &request.action)?;
    Ok(writer.finish())
}

pub(super) fn decode_request(bytes: &[u8]) -> Result<CredentialRequest, ProtocolError> {
    let mut reader = WireReader::new(bytes);
    let request = CredentialRequest {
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

pub(super) fn encode_update(update: &CredentialUpdate) -> Result<Vec<u8>, ProtocolError> {
    update.validate()?;
    let mut writer = WireWriter::new();
    writer.u64(update.document.get());
    writer.u64(update.request_id);
    write_json(&mut writer, &update.result)?;
    Ok(writer.finish())
}

pub(super) fn decode_update(bytes: &[u8]) -> Result<CredentialUpdate, ProtocolError> {
    let mut reader = WireReader::new(bytes);
    let update = CredentialUpdate {
        document: DocumentId::new(reader.u64()?)?,
        request_id: reader.u64()?,
        result: read_json(&mut reader)?,
    };
    reader.finish()?;
    update.validate()?;
    Ok(update)
}

fn write_json(writer: &mut WireWriter, value: &impl Serialize) -> Result<(), ProtocolError> {
    let text = serde_json::to_string(value)
        .map_err(|_| ProtocolError::InvalidPayload("credential contents"))?;
    if text.len() > MAX_CREDENTIAL_PAYLOAD_BYTES {
        return Err(ProtocolError::InvalidPayload("credential length"));
    }
    writer.string(&text)
}

fn read_json<T: DeserializeOwned>(reader: &mut WireReader) -> Result<T, ProtocolError> {
    let text = reader.string(MAX_CREDENTIAL_PAYLOAD_BYTES)?;
    serde_json::from_str(&text).map_err(|_| ProtocolError::InvalidPayload("credential contents"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer_protocol::{
        Attachment, Base64Bytes, BrowserMessage, CredentialAction, CredentialAssertion,
        CredentialDescriptor, CredentialError, CredentialValue, FrameReader, FrameWriter,
        RendererMessage, RendererSessionId, Requirement,
    };
    use std::io::Cursor;

    fn request(allow: Vec<CredentialDescriptor>) -> CredentialRequest {
        CredentialRequest {
            document: DocumentId::new(7).unwrap(),
            request_id: 42,
            client: crate::fetch::RequestClient {
                id: 0,
                opaque: false,
            },
            action: CredentialAction::Get(CredentialAssertion {
                challenge: Base64Bytes(vec![0, 250, 255]),
                rp_id: Some("example.com".into()),
                allow,
                user_verification: Requirement::Preferred,
                timeout_millis: 60_000,
            }),
        }
    }

    fn descriptor(bytes: usize) -> CredentialDescriptor {
        CredentialDescriptor {
            id: Base64Bytes(vec![9; bytes]),
            transports: vec!["internal".into()],
        }
    }

    #[test]
    fn requests_and_replies_cross_the_process_boundary() {
        let session = RendererSessionId::new(91).unwrap();
        // The largest list that is accepted also has to fit its frame.
        let request = RendererMessage::CredentialRequest(request(vec![descriptor(1023); 64]));
        let mut bytes = Vec::new();
        FrameWriter::new(&mut bytes, session)
            .send_renderer(&request)
            .unwrap();
        let mut reader = FrameReader::new(Cursor::new(bytes), session);
        assert_eq!(reader.read_renderer().unwrap(), request);

        for result in [
            Err(CredentialError::NotAllowed),
            Ok(CredentialValue::PlatformVerifier { available: true }),
            Ok(CredentialValue::Asserted {
                id: Base64Bytes(vec![1]),
                client_data: Base64Bytes(b"{}".to_vec()),
                authenticator_data: Base64Bytes(vec![2; 37]),
                signature: Base64Bytes(vec![3]),
                user_handle: None,
                attachment: Some(Attachment::CrossPlatform),
            }),
        ] {
            let update = BrowserMessage::CredentialUpdate(CredentialUpdate {
                document: DocumentId::new(7).unwrap(),
                request_id: 42,
                result,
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
        assert!(encode_request(&request(vec![descriptor(1); 65])).is_err());
        assert!(encode_request(&request(vec![descriptor(1024)])).is_err());
        assert!(encode_request(&request(vec![descriptor(0)])).is_err());
        let mut truncated = encode_request(&request(Vec::new())).unwrap();
        truncated.pop();
        assert!(decode_request(&truncated).is_err());
    }
}
