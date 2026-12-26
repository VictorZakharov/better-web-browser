//! Bounded wire form of the traffic of peer-to-peer connections.

use crate::renderer_protocol::wire::{WireReader, WireWriter};
use crate::renderer_protocol::{
    MAX_PEER_DATAGRAM_BYTES, MAX_PEER_DATAGRAMS, PeerDatagram, PeerSocket, PeerSocketCommand,
    PeerSocketEvent, PeerSocketOperation, PeerSocketUpdate, ProtocolError,
};
use std::net::{IpAddr, SocketAddr};

const MAX_LISTED: u32 = 64;
const MAX_NAME: usize = 256;

pub(super) fn encode_command(command: &PeerSocketCommand) -> Result<Vec<u8>, ProtocolError> {
    command.validate()?;
    let mut writer = WireWriter::new();
    writer.u64(command.document.get());
    writer.u32(command.connection);
    writer.u64(command.client.id);
    writer.bool(command.client.opaque);
    match &command.operation {
        PeerSocketOperation::Open => writer.u8(1),
        PeerSocketOperation::Resolve { request, host } => {
            writer.u8(2);
            writer.u32(*request);
            writer.string(host)?;
        }
        PeerSocketOperation::Send(datagrams) => {
            writer.u8(3);
            write_datagrams(&mut writer, datagrams)?;
        }
        PeerSocketOperation::Close => writer.u8(4),
    }
    Ok(writer.finish())
}

fn decode_operation(reader: &mut WireReader<'_>) -> Result<PeerSocketOperation, ProtocolError> {
    Ok(match reader.u8()? {
        1 => PeerSocketOperation::Open,
        2 => PeerSocketOperation::Resolve {
            request: reader.u32()?,
            host: reader.string(MAX_NAME)?,
        },
        3 => PeerSocketOperation::Send(read_datagrams(reader)?),
        4 => PeerSocketOperation::Close,
        _ => return Err(ProtocolError::InvalidPayload("peer socket operation")),
    })
}

pub(super) fn decode_command(bytes: &[u8]) -> Result<PeerSocketCommand, ProtocolError> {
    let mut reader = WireReader::new(bytes);
    let command = PeerSocketCommand {
        document: reader.document()?,
        connection: reader.u32()?,
        client: reader.client()?,
        operation: decode_operation(&mut reader)?,
    };
    reader.finish()?;
    command.validate()?;
    Ok(command)
}

pub(super) fn encode_update(update: &PeerSocketUpdate) -> Result<Vec<u8>, ProtocolError> {
    update.validate()?;
    let mut writer = WireWriter::new();
    writer.u64(update.document.get());
    writer.u32(update.connection);
    match &update.event {
        PeerSocketEvent::Opened(sockets) => {
            writer.u8(1);
            writer.u32(sockets.len() as u32);
            for socket in sockets {
                write_address(&mut writer, socket.address);
                writer.string(socket.name.as_deref().unwrap_or_default())?;
            }
        }
        PeerSocketEvent::Resolved { request, addresses } => {
            writer.u8(2);
            writer.u32(*request);
            writer.u32(addresses.len() as u32);
            for address in addresses {
                write_ip(&mut writer, *address);
            }
        }
        PeerSocketEvent::Received(datagrams) => {
            writer.u8(3);
            write_datagrams(&mut writer, datagrams)?;
        }
    }
    Ok(writer.finish())
}

fn decode_event(reader: &mut WireReader<'_>) -> Result<PeerSocketEvent, ProtocolError> {
    Ok(match reader.u8()? {
        1 => PeerSocketEvent::Opened(read_list(reader, MAX_LISTED, read_socket)?),
        2 => PeerSocketEvent::Resolved {
            request: reader.u32()?,
            addresses: read_list(reader, MAX_LISTED, read_ip)?,
        },
        3 => PeerSocketEvent::Received(read_datagrams(reader)?),
        _ => return Err(ProtocolError::InvalidPayload("peer socket event")),
    })
}

fn read_socket(reader: &mut WireReader<'_>) -> Result<PeerSocket, ProtocolError> {
    Ok(PeerSocket {
        address: read_address(reader)?,
        name: Some(reader.string(MAX_NAME)?).filter(|name| !name.is_empty()),
    })
}

pub(super) fn decode_update(bytes: &[u8]) -> Result<PeerSocketUpdate, ProtocolError> {
    let mut reader = WireReader::new(bytes);
    let update = PeerSocketUpdate {
        document: reader.document()?,
        connection: reader.u32()?,
        event: decode_event(&mut reader)?,
    };
    reader.finish()?;
    update.validate()?;
    Ok(update)
}

fn write_datagrams(
    writer: &mut WireWriter,
    datagrams: &[PeerDatagram],
) -> Result<(), ProtocolError> {
    writer.u32(datagrams.len() as u32);
    for datagram in datagrams {
        write_address(writer, datagram.socket);
        write_address(writer, datagram.remote);
        writer.bytes(&datagram.data)?;
    }
    Ok(())
}

fn read_datagrams(reader: &mut WireReader<'_>) -> Result<Vec<PeerDatagram>, ProtocolError> {
    read_list(reader, MAX_PEER_DATAGRAMS as u32, |reader| {
        Ok(PeerDatagram {
            socket: read_address(reader)?,
            remote: read_address(reader)?,
            data: reader.bytes(MAX_PEER_DATAGRAM_BYTES)?,
        })
    })
}

fn read_list<T>(
    reader: &mut WireReader<'_>,
    limit: u32,
    read: impl Fn(&mut WireReader<'_>) -> Result<T, ProtocolError>,
) -> Result<Vec<T>, ProtocolError> {
    let length = reader.u32()?;
    if length > limit {
        return Err(ProtocolError::InvalidPayload("peer socket list"));
    }
    (0..length).map(|_| read(reader)).collect()
}

fn write_address(writer: &mut WireWriter, address: SocketAddr) {
    write_ip(writer, address.ip());
    writer.u16(address.port());
}

fn read_address(reader: &mut WireReader<'_>) -> Result<SocketAddr, ProtocolError> {
    Ok(SocketAddr::new(read_ip(reader)?, reader.u16()?))
}

fn write_ip(writer: &mut WireWriter, address: IpAddr) {
    writer.bool(address.is_ipv6());
    match address {
        IpAddr::V4(address) => writer.u32(address.to_bits()),
        IpAddr::V6(address) => writer.u128(address.to_bits()),
    }
}

fn read_ip(reader: &mut WireReader<'_>) -> Result<IpAddr, ProtocolError> {
    Ok(if reader.bool()? {
        IpAddr::V6(reader.u128()?.into())
    } else {
        IpAddr::V4(reader.u32()?.into())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::RequestClient;
    use crate::renderer_protocol::DocumentId;

    fn datagram() -> PeerDatagram {
        PeerDatagram {
            socket: "192.0.2.1:5000".parse().unwrap(),
            remote: "[2001:db8::7]:3478".parse().unwrap(),
            data: vec![1, 2, 3],
        }
    }

    fn command(operation: PeerSocketOperation) -> PeerSocketCommand {
        PeerSocketCommand {
            document: DocumentId::new(4).unwrap(),
            connection: 7,
            client: RequestClient {
                id: 9,
                opaque: true,
            },
            operation,
        }
    }

    fn update(event: PeerSocketEvent) -> PeerSocketUpdate {
        PeerSocketUpdate {
            document: DocumentId::new(4).unwrap(),
            connection: 7,
            event,
        }
    }

    #[test]
    fn messages_roundtrip_and_reject_truncation() {
        for operation in [
            PeerSocketOperation::Open,
            PeerSocketOperation::Close,
            PeerSocketOperation::Send(vec![datagram(), datagram()]),
            PeerSocketOperation::Resolve {
                request: 3,
                host: "stun.example".into(),
            },
        ] {
            let command = command(operation);
            let bytes = encode_command(&command).unwrap();
            assert_eq!(decode_command(&bytes).unwrap(), command);
            assert!(decode_command(&bytes[..bytes.len() - 1]).is_err());
        }
        for event in [
            PeerSocketEvent::Opened(vec![
                PeerSocket {
                    address: datagram().socket,
                    name: Some("a.local".into()),
                },
                PeerSocket {
                    address: datagram().remote,
                    name: None,
                },
            ]),
            PeerSocketEvent::Resolved {
                request: 3,
                addresses: vec!["::1".parse().unwrap()],
            },
            PeerSocketEvent::Received(vec![datagram()]),
        ] {
            let update = update(event);
            let bytes = encode_update(&update).unwrap();
            assert_eq!(decode_update(&bytes).unwrap(), update);
            assert!(decode_update(&bytes[..bytes.len() - 1]).is_err());
        }
    }

    #[test]
    fn oversized_and_empty_messages_are_refused() {
        let large = PeerDatagram {
            data: vec![0; MAX_PEER_DATAGRAM_BYTES + 1],
            ..datagram()
        };
        for datagrams in [
            Vec::new(),
            vec![large],
            vec![datagram(); MAX_PEER_DATAGRAMS + 1],
        ] {
            assert!(encode_command(&command(PeerSocketOperation::Send(datagrams))).is_err());
        }
        let host = "a".repeat(254);
        let resolve = PeerSocketOperation::Resolve { request: 1, host };
        assert!(encode_command(&command(resolve)).is_err());
    }
}
