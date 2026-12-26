use crate::renderer_protocol::{ProtocolError, TestCommand};

pub(super) fn encode(command: TestCommand) -> Vec<u8> {
    let mut payload = Vec::new();
    match command {
        TestCommand::InternalError => payload.push(10),
        TestCommand::NativeDiagnostics => payload.push(12),
        TestCommand::DocumentError => payload.push(11),
        TestCommand::Crash => payload.push(1),
        TestCommand::Hang => payload.push(2),
        TestCommand::WriteMalformedFrame => payload.push(3),
        TestCommand::ProbeRestrictions { loopback_port } => {
            payload.push(4);
            payload.extend_from_slice(&loopback_port.to_le_bytes());
        }
        TestCommand::AccessViolation => payload.push(5),
        TestCommand::OutOfMemory => payload.push(6),
        TestCommand::StackOverflow => payload.push(7),
        TestCommand::DelayCommandRead { millis } => {
            payload.push(8);
            payload.extend_from_slice(&millis.to_le_bytes());
        }
        TestCommand::Padding { bytes } => {
            payload.push(9);
            payload.extend_from_slice(&bytes.to_le_bytes());
            payload.resize(3 + usize::from(bytes), 0);
        }
    }
    payload
}

pub(super) fn decode(payload: &[u8]) -> Result<TestCommand, ProtocolError> {
    match payload {
        [10] => Ok(TestCommand::InternalError),
        [11] => Ok(TestCommand::DocumentError),
        [12] => Ok(TestCommand::NativeDiagnostics),
        [1] => Ok(TestCommand::Crash),
        [2] => Ok(TestCommand::Hang),
        [3] => Ok(TestCommand::WriteMalformedFrame),
        [4, low, high] => Ok(TestCommand::ProbeRestrictions {
            loopback_port: u16::from_le_bytes([*low, *high]),
        }),
        [5] => Ok(TestCommand::AccessViolation),
        [6] => Ok(TestCommand::OutOfMemory),
        [7] => Ok(TestCommand::StackOverflow),
        [8, low, high] => Ok(TestCommand::DelayCommandRead {
            millis: u16::from_le_bytes([*low, *high]),
        }),
        [9, low, high, padding @ ..]
            if padding.len() == usize::from(u16::from_le_bytes([*low, *high]))
                && padding.iter().all(|byte| *byte == 0) =>
        {
            Ok(TestCommand::Padding {
                bytes: u16::from_le_bytes([*low, *high]),
            })
        }
        _ => Err(ProtocolError::InvalidPayload("test command")),
    }
}
