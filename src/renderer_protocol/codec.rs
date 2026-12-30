mod payload;
mod video;

use self::payload::{decode_browser, decode_renderer, encode_browser, encode_renderer};
use super::{
    BrowserMessage, HEADER_LENGTH, MAGIC, MAX_CONTROL_PAYLOAD, MAX_FRAME_PAYLOAD, PROTOCOL_MAJOR,
    PROTOCOL_MINOR, RendererMessage, RendererSessionId,
};
use std::fmt;
use std::io::{Read, Write};

const FLAG_NONE: u16 = 0;

#[derive(Debug)]
pub enum ProtocolError {
    Io(std::io::Error),
    InvalidMagic,
    IncompatibleVersion { major: u16, minor: u16 },
    ReservedFlags(u16),
    PayloadTooLarge(u32),
    WrongSession { expected: u64, actual: u64 },
    WrongSequence { expected: u64, actual: u64 },
    SequenceExhausted,
    UnexpectedMessage(u16),
    InvalidPayload(&'static str),
    InvalidUtf8,
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "IPC I/O failed: {error}"),
            Self::InvalidMagic => formatter.write_str("invalid IPC frame magic"),
            Self::IncompatibleVersion { major, minor } => {
                write!(formatter, "incompatible IPC version {major}.{minor}")
            }
            Self::ReservedFlags(flags) => write!(formatter, "reserved IPC flags: {flags:#x}"),
            Self::PayloadTooLarge(length) => {
                write!(formatter, "IPC payload is too large: {length}")
            }
            Self::WrongSession { expected, actual } => {
                write!(formatter, "stale IPC session {actual}; expected {expected}")
            }
            Self::WrongSequence { expected, actual } => {
                write!(
                    formatter,
                    "invalid IPC sequence {actual}; expected {expected}"
                )
            }
            Self::SequenceExhausted => formatter.write_str("IPC sequence exhausted"),
            Self::UnexpectedMessage(kind) => write!(formatter, "unexpected IPC message {kind}"),
            Self::InvalidPayload(field) => write!(formatter, "invalid IPC payload: {field}"),
            Self::InvalidUtf8 => formatter.write_str("IPC string is not UTF-8"),
        }
    }
}

impl std::error::Error for ProtocolError {}

impl From<std::io::Error> for ProtocolError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

pub struct FrameWriter<W> {
    inner: W,
    session: RendererSessionId,
    next_sequence: u64,
}

/// Payloads up to this size are copied behind their header instead of written separately.
const JOINED_PAYLOAD: usize = 4096;

impl<W: Write> FrameWriter<W> {
    pub fn new(inner: W, session: RendererSessionId) -> Self {
        Self {
            inner,
            session,
            next_sequence: 1,
        }
    }

    pub fn send_browser(&mut self, message: &BrowserMessage) -> Result<(), ProtocolError> {
        let (kind, payload) = encode_browser(message)?;
        self.write_frame(kind, &payload)
    }

    pub fn send_renderer(&mut self, message: &RendererMessage) -> Result<(), ProtocolError> {
        let (kind, payload) = encode_renderer(message)?;
        self.write_frame(kind, &payload)
    }

    pub fn into_inner(self) -> W {
        self.inner
    }

    pub(crate) fn inner_mut(&mut self) -> &mut W {
        &mut self.inner
    }

    /// Checks the length and returns the header of the next frame.
    fn next_header(
        &mut self,
        kind: u16,
        length: usize,
    ) -> Result<[u8; HEADER_LENGTH], ProtocolError> {
        if length > payload_limit(kind) {
            return Err(ProtocolError::PayloadTooLarge(length as u32));
        }
        let sequence = self.next_sequence;
        self.next_sequence = sequence
            .checked_add(1)
            .ok_or(ProtocolError::SequenceExhausted)?;
        let mut header = [0_u8; HEADER_LENGTH];
        header[..4].copy_from_slice(&MAGIC);
        put_u16(&mut header[4..6], PROTOCOL_MAJOR);
        put_u16(&mut header[6..8], PROTOCOL_MINOR);
        put_u16(&mut header[8..10], kind);
        put_u16(&mut header[10..12], FLAG_NONE);
        put_u32(&mut header[12..16], length as u32);
        put_u64(&mut header[16..24], self.session.get());
        put_u64(&mut header[24..32], sequence);
        Ok(header)
    }

    fn write_frame(&mut self, kind: u16, payload: &[u8]) -> Result<(), ProtocolError> {
        let header = self.next_header(kind, payload.len())?;
        if payload.len() <= JOINED_PAYLOAD {
            // One pipe write, and one wake-up of the reader, for the many small messages.
            let mut frame = [0_u8; HEADER_LENGTH + JOINED_PAYLOAD];
            frame[..HEADER_LENGTH].copy_from_slice(&header);
            frame[HEADER_LENGTH..][..payload.len()].copy_from_slice(payload);
            self.inner
                .write_all(&frame[..HEADER_LENGTH + payload.len()])?;
        } else {
            self.inner.write_all(&header)?;
            self.inner.write_all(payload)?;
        }
        self.inner.flush()?;
        Ok(())
    }
}

pub struct FrameReader<R> {
    /// Holds a small message's header and payload after one read of the pipe.
    inner: std::io::BufReader<R>,
    session: RendererSessionId,
    next_sequence: u64,
    max_payload: usize,
}

impl<R: Read> FrameReader<R> {
    pub fn new(inner: R, session: RendererSessionId) -> Self {
        Self {
            inner: std::io::BufReader::new(inner),
            session,
            next_sequence: 1,
            max_payload: MAX_FRAME_PAYLOAD.max(crate::limits::MAX_STORAGE_SYNC_FRAME_BYTES),
        }
    }

    pub fn with_max_payload(mut self, maximum: usize) -> Self {
        self.max_payload =
            maximum.min(MAX_FRAME_PAYLOAD.max(crate::limits::MAX_STORAGE_SYNC_FRAME_BYTES));
        self
    }

    pub fn read_browser(&mut self) -> Result<BrowserMessage, ProtocolError> {
        let (kind, length) = self.read_header(Direction::Browser)?;
        decode_browser(kind, &self.read_payload(length)?)
    }

    pub fn read_renderer(&mut self) -> Result<RendererMessage, ProtocolError> {
        let (kind, length) = self.read_header(Direction::Renderer)?;
        if kind == video::FRAME_KIND {
            return self.read_video(length).map(RendererMessage::VideoFrame);
        }
        decode_renderer(kind, &self.read_payload(length)?)
    }

    /// Checks everything before the session, and returns the kind and payload length.
    fn accept_kind(
        &self,
        header: &[u8; HEADER_LENGTH],
        direction: Direction,
    ) -> Result<(u16, u32), ProtocolError> {
        if header[..4] != MAGIC {
            return Err(ProtocolError::InvalidMagic);
        }
        let major = get_u16(&header[4..6]);
        let minor = get_u16(&header[6..8]);
        if major != PROTOCOL_MAJOR || minor > PROTOCOL_MINOR {
            return Err(ProtocolError::IncompatibleVersion { major, minor });
        }
        let kind = get_u16(&header[8..10]);
        if !direction.allows(kind) {
            return Err(ProtocolError::UnexpectedMessage(kind));
        }
        let flags = get_u16(&header[10..12]);
        if flags != FLAG_NONE {
            return Err(ProtocolError::ReservedFlags(flags));
        }
        let payload_length = get_u32(&header[12..16]);
        if payload_length as usize > self.max_payload.min(payload_limit(kind)) {
            return Err(ProtocolError::PayloadTooLarge(payload_length));
        }
        Ok((kind, payload_length))
    }

    fn read_header(&mut self, direction: Direction) -> Result<(u16, usize), ProtocolError> {
        let mut header = [0_u8; HEADER_LENGTH];
        self.inner.read_exact(&mut header)?;
        let (kind, payload_length) = self.accept_kind(&header, direction)?;

        let session = get_u64(&header[16..24]);
        if session != self.session.get() {
            return Err(ProtocolError::WrongSession {
                expected: self.session.get(),
                actual: session,
            });
        }
        let sequence = get_u64(&header[24..32]);
        if sequence != self.next_sequence {
            return Err(ProtocolError::WrongSequence {
                expected: self.next_sequence,
                actual: sequence,
            });
        }
        self.next_sequence = sequence
            .checked_add(1)
            .ok_or(ProtocolError::SequenceExhausted)?;
        Ok((kind, payload_length as usize))
    }

    fn read_payload(&mut self, length: usize) -> Result<Vec<u8>, ProtocolError> {
        let mut payload = vec![0_u8; length];
        self.inner.read_exact(&mut payload)?;
        Ok(payload)
    }
}

#[derive(Clone, Copy)]
enum Direction {
    Browser,
    Renderer,
}

impl Direction {
    fn allows(self, kind: u16) -> bool {
        match self {
            Self::Browser => matches!(
                kind,
                1 | 3
                    | 5
                    | 7
                    | 0x0101
                    | 0x0103
                    | 0x0105
                    | 0x0107
                    | 0x0109
                    | 0x0111
                    | 0x0113
                    | 0x0115
                    | 0x0117
                    | 0x0121
                    | 0x0123
                    | 0x0125
                    | 0x0131
                    | 0x0133
                    | 0x0135
                    | 0x0137
                    | 0x0138
                    | 0x0141
                    | 0x0143
                    | 0x0145
                    | 0x0147
                    | 0x0149
                    | 0x014b
                    | 0x014d
                    | 0x014f
                    | 0x0151
                    | 0x0153
                    | 0x0155
                    | 0x0157
                    | 0x0159
                    | 0x0171
                    | 0x0181
                    | 0x0191
                    | 0x01a1
                    | 0x01b1
                    | 0x01c1
                    | 0x0231
                    | 0x0233
                    | 0x0241
                    | 0x0251
                    | 0x0253
                    | 0x0261
                    | 0x0271
                    | 0x0281
                    | 0x0291
                    | 0x01d1
                    | 0x01f1
                    | 0x0201
                    | 0x0211
                    | 0x0221
                    | 0x8001
            ),
            Self::Renderer => matches!(
                kind,
                2 | 4
                    | 6
                    | 8
                    | 0x0102
                    | 0x0104
                    | 0x0106
                    | 0x0108
                    | 0x010a
                    | 0x010c
                    | 0x0112
                    | 0x0114
                    | 0x0116
                    | 0x0118
                    | 0x011a
                    | 0x011e
                    | 0x0120
                    | 0x0122
                    | 0x0132
                    | 0x0134
                    | 0x0136
                    | 0x013a
                    | 0x0150
                    | 0x0152
                    | 0x0156
                    | 0x0160
                    | 0x0170
                    | 0x0180
                    | 0x0190
                    | 0x01a0
                    | 0x01b0
                    | 0x01c0
                    | 0x0230
                    | 0x0240
                    | 0x01d0
                    | 0x01e0
                    | 0x01f0
                    | 0x0200
                    | 0x0210
                    | 0x0220
                    | 0x0260
                    | 0x0270
                    | 0x0280
                    | 0x0290
                    | 0x8002
            ),
        }
    }
}

fn payload_limit(kind: u16) -> usize {
    match kind {
        0x0134 => crate::limits::MAX_STORAGE_WRITE_FRAME_BYTES,
        0x0135 => crate::limits::MAX_STORAGE_FRAME_BYTES,
        0x0138 => crate::limits::MAX_STORAGE_SYNC_FRAME_BYTES,
        0x0180 | 0x0181 => crate::limits::MAX_INDEXED_DB_IPC_BYTES + 64,
        0x01f0 | 0x01f1 => super::MAX_CLIPBOARD_TEXT_BYTES + 128,
        0x0260 | 0x0261 => super::MAX_CREDENTIAL_PAYLOAD_BYTES + 64,
        0x0270 | 0x0271 => super::MAX_WORKER_SERVICE_PAYLOAD_BYTES + 64,
        0x0280 | 0x0281 => MAX_FRAME_PAYLOAD,
        0x0290 | 0x0291 => super::MAX_DEVICE_PAYLOAD_BYTES + 64,
        0x0233 => super::MAX_CAPTURE_FRAME_BYTES + 64,
        // Document, request, response, and presentation body chunks are the only bulk frames.
        0x0103 | 0x0106 | 0x0113 | 0x0114 | 0x0160 => MAX_FRAME_PAYLOAD,
        _ => MAX_CONTROL_PAYLOAD,
    }
}

fn put_u16(output: &mut [u8], value: u16) {
    output.copy_from_slice(&value.to_le_bytes());
}

fn put_u32(output: &mut [u8], value: u32) {
    output.copy_from_slice(&value.to_le_bytes());
}

fn put_u64(output: &mut [u8], value: u64) {
    output.copy_from_slice(&value.to_le_bytes());
}

fn get_u16(input: &[u8]) -> u16 {
    u16::from_le_bytes(input[..2].try_into().expect("validated u16 slice"))
}

fn get_u32(input: &[u8]) -> u32 {
    u32::from_le_bytes(input[..4].try_into().expect("validated u32 slice"))
}

fn get_u64(input: &[u8]) -> u64 {
    u64::from_le_bytes(input[..8].try_into().expect("validated u64 slice"))
}
