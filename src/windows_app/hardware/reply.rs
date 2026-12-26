//! The way back to the document that asked.

use super::Outcome;
use better_web_browser::renderer_process::DeviceUpdateSink;
use better_web_browser::renderer_protocol::{DeviceEvent, DeviceReply, DeviceUpdate, DocumentId};
use std::time::{Duration, Instant};

#[derive(Clone)]
pub(super) struct Reply {
    pub(super) sink: DeviceUpdateSink,
    pub(super) document: DocumentId,
    pub(super) request_id: u64,
}

impl Reply {
    pub(super) fn send(&self, outcome: Outcome) {
        self.deliver(self.request_id, described(outcome));
    }

    /// For what comes so often that a page which has no room for the answer can do without it.
    pub(super) fn answer_at_once(&self, outcome: Outcome) {
        let _ = self.sink.try_send(DeviceUpdate {
            document: self.document,
            request_id: self.request_id,
            reply: described(outcome),
        });
    }

    /// The same from the browser's main thread, which must not wait.
    pub(super) fn answer(self, outcome: Outcome) {
        let _ = std::thread::Builder::new()
            .name("breeze-hardware".into())
            .spawn(move || self.send(outcome));
    }

    pub(super) fn event(&self, event: DeviceEvent) {
        self.deliver(0, DeviceReply::Event(event));
    }

    /// Devices can produce values faster than a busy page takes them, so their threads wait for
    /// room. A document that has gone away, or that stays busy for this long, gets nothing.
    fn deliver(&self, request_id: u64, reply: DeviceReply) {
        const PATIENCE: Duration = Duration::from_secs(10);
        let started = Instant::now();
        let mut update = DeviceUpdate {
            document: self.document,
            request_id,
            reply,
        };
        while let Err(Some(returned)) = self.sink.try_send(update) {
            if started.elapsed() >= PATIENCE {
                return;
            }
            update = returned;
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn described(outcome: Outcome) -> DeviceReply {
    match outcome {
        Ok(value) => DeviceReply::Value(value),
        Err(failure) => DeviceReply::Error {
            name: failure.0,
            message: failure.1,
        },
    }
}
