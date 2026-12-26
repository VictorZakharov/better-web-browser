//! Delivery of browser messages about shared and service workers, in order.

use super::*;

impl Broker {
    pub(super) fn process_worker_service_updates(&mut self) {
        for _ in 0..crate::limits::MAX_QUEUED_FETCH_STREAM_CHUNKS {
            if !self.writer().has_page_command_capacity() {
                break;
            }
            let Ok(update) = self.resources().worker_service_updates.try_recv() else {
                break;
            };
            if self.active_document != Some(update.document) {
                continue;
            }
            if let Err(error) = self
                .writer()
                .send_browser(&BrowserMessage::WorkerServiceUpdate(update))
            {
                self.protocol_failure(error.to_string());
                break;
            }
        }
    }
}
