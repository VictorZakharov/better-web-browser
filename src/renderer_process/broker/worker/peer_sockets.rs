//! Delivery of what peer-to-peer connections receive, in order.

use super::*;

impl Broker {
    pub(super) fn process_peer_socket_updates(&mut self) {
        for _ in 0..crate::limits::MAX_QUEUED_FETCH_STREAM_CHUNKS {
            if !self.writer().has_page_command_capacity() {
                break;
            }
            let Ok(update) = self.resources().peer_socket_updates.try_recv() else {
                break;
            };
            if self.active_document != Some(update.document) {
                continue;
            }
            if let Err(error) = self
                .writer()
                .send_browser(&BrowserMessage::PeerSocketUpdate(update))
            {
                self.protocol_failure(error.to_string());
                break;
            }
        }
    }
}
