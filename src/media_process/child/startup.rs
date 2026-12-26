use super::super::launcher::MediaStartupFault;
use super::containment_report;
use crate::media_protocol::{
    MEDIA_HEADER_LENGTH, MEDIA_MAGIC, MEDIA_PROTOCOL_MAJOR, MEDIA_PROTOCOL_MINOR, MediaFrameWriter,
    MediaSessionId, Nonce, WorkerMediaMessage,
};
use std::fs::File;
use std::io::Write;

/// Answers the handshake in the requested wrong way, for the broker's tests.
pub(super) fn inject_fault(
    fault: MediaStartupFault,
    mut writer: MediaFrameWriter<File>,
    session: MediaSessionId,
) -> Result<(), String> {
    match fault {
        MediaStartupFault::WrongNonce => writer
            .send_worker(&WorkerMediaMessage::Ready {
                nonce: Nonce::new([0; 32]),
                containment: containment_report()?,
            })
            .map_err(|error| error.to_string()),
        MediaStartupFault::MalformedFrame => writer
            .into_inner()
            .write_all(&[0; MEDIA_HEADER_LENGTH])
            .map_err(|error| format!("write malformed media test frame: {error}")),
        MediaStartupFault::OversizedFrame => write_raw_header(
            writer.into_inner(),
            session,
            MEDIA_PROTOCOL_MAJOR,
            (crate::limits::MAX_MEDIA_CONTROL_PAYLOAD + 1) as u32,
        ),
        MediaStartupFault::IncompatibleVersion => {
            write_raw_header(writer.into_inner(), session, MEDIA_PROTOCOL_MAJOR + 1, 0)
        }
        MediaStartupFault::Silent => unreachable!(),
    }
}

fn write_raw_header(
    mut output: File,
    session: MediaSessionId,
    major: u16,
    payload_length: u32,
) -> Result<(), String> {
    let mut header = [0_u8; MEDIA_HEADER_LENGTH];
    header[..4].copy_from_slice(&MEDIA_MAGIC);
    header[4..6].copy_from_slice(&major.to_le_bytes());
    header[6..8].copy_from_slice(&MEDIA_PROTOCOL_MINOR.to_le_bytes());
    header[8..10].copy_from_slice(&2_u16.to_le_bytes());
    header[12..16].copy_from_slice(&payload_length.to_le_bytes());
    header[16..24].copy_from_slice(&session.get().to_le_bytes());
    header[24..32].copy_from_slice(&1_u64.to_le_bytes());
    output
        .write_all(&header)
        .map_err(|error| format!("write raw media test frame: {error}"))
}
