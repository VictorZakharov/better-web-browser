//! Request and update frames of the browser services a page can use. Each service has one codec
//! module; its renderer messages have even kinds and its browser messages odd ones.

use crate::renderer_protocol::ProtocolError;

pub(super) mod channels;
pub(super) mod media;
pub(super) mod prompts;

fn frame(
    kind: u16,
    payload: Result<Vec<u8>, ProtocolError>,
) -> Result<(u16, Vec<u8>), ProtocolError> {
    payload.map(|payload| (kind, payload))
}
