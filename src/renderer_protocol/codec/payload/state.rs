use crate::limits::{
    MAX_COOKIE_ASSIGNMENT_BYTES, MAX_COOKIE_HEADER_BYTES, MAX_STORAGE_KEY_BYTES,
    MAX_STORAGE_VALUE_BYTES,
};
use crate::renderer_protocol::wire::{WireReader, WireWriter};
use crate::renderer_protocol::{
    BrowserMessage, CookieMutation, CookieStateSnapshot, PolicyMutation, ProtocolError,
    RendererMessage, StateSnapshotApplied, StateSnapshotKind, StorageMutationRequest,
    StorageSnapshotEnd, StorageSnapshotEntry, StorageSnapshotStart,
};
use crate::storage::{StorageAreaKind, StorageEntry, StorageMutation, StorageOperation};

pub(super) fn encode_browser_state(
    message: &BrowserMessage,
) -> Result<(u16, Vec<u8>), ProtocolError> {
    let mut writer = WireWriter::new();
    let kind = match message {
        BrowserMessage::CookieSnapshot(snapshot) => {
            encode_cookie_snapshot(&mut writer, snapshot)?;
            0x0131
        }
        BrowserMessage::StorageSnapshotStart(start) => {
            start.validate()?;
            writer.u64(start.document.get());
            writer.u8(area_tag(start.area));
            writer.u64(start.version);
            writer.u32(start.entry_count);
            0x0133
        }
        BrowserMessage::StorageSnapshotEntry(item) => {
            encode_snapshot_entry(&mut writer, item)?;
            0x0135
        }
        BrowserMessage::StorageSnapshotEnd(end) => {
            end.validate()?;
            writer.u64(end.document.get());
            writer.u8(area_tag(end.area));
            writer.u64(end.version);
            0x0137
        }
        _ => return Err(ProtocolError::InvalidPayload("browser state message")),
    };
    Ok((kind, writer.finish()))
}

fn encode_cookie_snapshot(
    writer: &mut WireWriter,
    snapshot: &CookieStateSnapshot,
) -> Result<(), ProtocolError> {
    snapshot.validate()?;
    writer.u64(snapshot.document.get());
    writer.u64(snapshot.version);
    writer.string(&snapshot.header)
}

fn encode_snapshot_entry(
    writer: &mut WireWriter,
    item: &StorageSnapshotEntry,
) -> Result<(), ProtocolError> {
    item.validate()?;
    writer.u64(item.document.get());
    writer.u8(area_tag(item.area));
    writer.storage_string(&item.entry.key)?;
    writer.storage_string(&item.entry.value)
}

pub(super) fn decode_browser_state(
    kind: u16,
    payload: &[u8],
) -> Result<BrowserMessage, ProtocolError> {
    let mut reader = WireReader::new(payload);
    let message = match kind {
        0x0131 => decode_cookie_snapshot(&mut reader).map(BrowserMessage::CookieSnapshot),
        0x0133 => decode_snapshot_start(&mut reader).map(BrowserMessage::StorageSnapshotStart),
        0x0135 => decode_snapshot_entry(&mut reader).map(BrowserMessage::StorageSnapshotEntry),
        0x0137 => decode_snapshot_end(&mut reader).map(BrowserMessage::StorageSnapshotEnd),
        _ => Err(ProtocolError::UnexpectedMessage(kind)),
    }?;
    reader.finish()?;
    Ok(message)
}

fn decode_cookie_snapshot(
    reader: &mut WireReader<'_>,
) -> Result<CookieStateSnapshot, ProtocolError> {
    let snapshot = CookieStateSnapshot {
        document: reader.document()?,
        version: reader.nonzero("cookie snapshot")?,
        header: reader.string(MAX_COOKIE_HEADER_BYTES)?,
    };
    snapshot.validate()?;
    Ok(snapshot)
}

fn decode_snapshot_start(
    reader: &mut WireReader<'_>,
) -> Result<StorageSnapshotStart, ProtocolError> {
    let start = StorageSnapshotStart {
        document: reader.document()?,
        area: reader.u8().and_then(decode_area)?,
        version: reader.nonzero("storage snapshot")?,
        entry_count: reader.u32()?,
    };
    start.validate()?;
    Ok(start)
}

fn decode_snapshot_entry(
    reader: &mut WireReader<'_>,
) -> Result<StorageSnapshotEntry, ProtocolError> {
    let item = StorageSnapshotEntry {
        document: reader.document()?,
        area: reader.u8().and_then(decode_area)?,
        entry: StorageEntry {
            key: reader.storage_string(MAX_STORAGE_KEY_BYTES)?,
            value: reader.storage_string(MAX_STORAGE_VALUE_BYTES)?,
        },
    };
    item.validate()?;
    Ok(item)
}

fn decode_snapshot_end(reader: &mut WireReader<'_>) -> Result<StorageSnapshotEnd, ProtocolError> {
    let end = StorageSnapshotEnd {
        document: reader.document()?,
        area: reader.u8().and_then(decode_area)?,
        version: reader.nonzero("storage snapshot")?,
    };
    end.validate()?;
    Ok(end)
}

pub(super) fn encode_renderer_state(
    message: &RendererMessage,
) -> Result<(u16, Vec<u8>), ProtocolError> {
    let mut writer = WireWriter::new();
    let kind = match message {
        RendererMessage::CookieMutation(mutation) => {
            mutation.validate()?;
            writer.u64(mutation.document.get());
            writer.string(&mutation.assignment)?;
            0x0132
        }
        RendererMessage::PolicyMutation(mutation) => {
            encode_policy_mutation(&mut writer, mutation)?;
            0x013a
        }
        RendererMessage::StorageMutation(request) => {
            encode_storage_mutation(&mut writer, request)?;
            0x0134
        }
        RendererMessage::StateSnapshotApplied(applied) => {
            applied.validate()?;
            writer.u64(applied.document.get());
            writer.u8(snapshot_kind_tag(applied.kind));
            writer.u64(applied.version);
            0x0136
        }
        _ => return Err(ProtocolError::InvalidPayload("renderer state message")),
    };
    Ok((kind, writer.finish()))
}

fn encode_policy_mutation(
    writer: &mut WireWriter,
    mutation: &PolicyMutation,
) -> Result<(), ProtocolError> {
    mutation.validate()?;
    writer.u64(mutation.document.get());
    writer.u64(mutation.client_id);
    writer.string(&mutation.serialized)
}

fn encode_storage_mutation(
    writer: &mut WireWriter,
    request: &StorageMutationRequest,
) -> Result<(), ProtocolError> {
    request.validate()?;
    writer.u64(request.document.get());
    writer.u8(area_tag(request.mutation.area));
    writer.u64(request.mutation.expected_version);
    writer.u64(request.sequence);
    writer.string(&request.source_url)?;
    match &request.mutation.operation {
        StorageOperation::Set { key, value } => {
            writer.u8(1);
            writer.storage_string(key)?;
            writer.storage_string(value)?;
        }
        StorageOperation::Remove { key } => {
            writer.u8(2);
            writer.storage_string(key)?;
        }
        StorageOperation::Clear => writer.u8(3),
    }
    Ok(())
}

pub(super) fn decode_renderer_state(
    kind: u16,
    payload: &[u8],
) -> Result<RendererMessage, ProtocolError> {
    let mut reader = WireReader::new(payload);
    let message = match kind {
        0x0132 => decode_cookie_mutation(&mut reader).map(RendererMessage::CookieMutation),
        0x013a => decode_policy_mutation(&mut reader).map(RendererMessage::PolicyMutation),
        0x0134 => decode_storage_mutation(&mut reader).map(RendererMessage::StorageMutation),
        0x0136 => decode_snapshot_applied(&mut reader).map(RendererMessage::StateSnapshotApplied),
        _ => Err(ProtocolError::UnexpectedMessage(kind)),
    }?;
    reader.finish()?;
    Ok(message)
}

fn decode_cookie_mutation(reader: &mut WireReader<'_>) -> Result<CookieMutation, ProtocolError> {
    let mutation = CookieMutation {
        document: reader.document()?,
        assignment: reader.string(MAX_COOKIE_ASSIGNMENT_BYTES)?,
    };
    mutation.validate()?;
    Ok(mutation)
}

fn decode_policy_mutation(reader: &mut WireReader<'_>) -> Result<PolicyMutation, ProtocolError> {
    let mutation = PolicyMutation {
        document: reader.document()?,
        client_id: reader.u64()?,
        serialized: reader.string(16 * 1024)?,
    };
    mutation.validate()?;
    Ok(mutation)
}

fn decode_storage_mutation(
    reader: &mut WireReader<'_>,
) -> Result<StorageMutationRequest, ProtocolError> {
    let document = reader.document()?;
    let area = reader.u8().and_then(decode_area)?;
    let expected_version = reader.nonzero("storage mutation")?;
    let sequence = reader.nonzero("storage sequence")?;
    let source_url = reader.string(crate::limits::MAX_URL_BYTES)?;
    let operation = decode_storage_operation(reader)?;
    let request = StorageMutationRequest {
        document,
        sequence,
        source_url,
        mutation: StorageMutation {
            area,
            expected_version,
            operation,
        },
    };
    request.validate()?;
    Ok(request)
}

fn decode_storage_operation(
    reader: &mut WireReader<'_>,
) -> Result<StorageOperation, ProtocolError> {
    Ok(match reader.u8()? {
        1 => StorageOperation::Set {
            key: reader.storage_string(MAX_STORAGE_KEY_BYTES)?,
            value: reader.storage_string(MAX_STORAGE_VALUE_BYTES)?,
        },
        2 => StorageOperation::Remove {
            key: reader.storage_string(MAX_STORAGE_KEY_BYTES)?,
        },
        3 => StorageOperation::Clear,
        _ => return Err(ProtocolError::InvalidPayload("storage mutation operation")),
    })
}

fn decode_snapshot_applied(
    reader: &mut WireReader<'_>,
) -> Result<StateSnapshotApplied, ProtocolError> {
    let applied = StateSnapshotApplied {
        document: reader.document()?,
        kind: reader.u8().and_then(decode_snapshot_kind)?,
        version: reader.nonzero("state snapshot acknowledgement")?,
    };
    applied.validate()?;
    Ok(applied)
}

pub(super) fn area_tag(area: StorageAreaKind) -> u8 {
    match area {
        StorageAreaKind::Local => 1,
        StorageAreaKind::Session => 2,
    }
}

pub(super) fn decode_area(tag: u8) -> Result<StorageAreaKind, ProtocolError> {
    match tag {
        1 => Ok(StorageAreaKind::Local),
        2 => Ok(StorageAreaKind::Session),
        _ => Err(ProtocolError::InvalidPayload("storage area")),
    }
}

fn snapshot_kind_tag(kind: StateSnapshotKind) -> u8 {
    match kind {
        StateSnapshotKind::Cookie => 1,
        StateSnapshotKind::LocalStorage => 2,
        StateSnapshotKind::SessionStorage => 3,
    }
}

fn decode_snapshot_kind(tag: u8) -> Result<StateSnapshotKind, ProtocolError> {
    match tag {
        1 => Ok(StateSnapshotKind::Cookie),
        2 => Ok(StateSnapshotKind::LocalStorage),
        3 => Ok(StateSnapshotKind::SessionStorage),
        _ => Err(ProtocolError::InvalidPayload("state snapshot kind")),
    }
}
