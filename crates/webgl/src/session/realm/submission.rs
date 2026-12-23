//! A bounded queue of void batches per realm, plus one caller-side list.
//! Commands remain owned and FIFO; queries drain both. A slower owner holds the caller back
//! only once the queue is full, so script and driver work overlap within a frame.
//! Small owned uploads join that FIFO instead of forcing a thread round trip.
use super::*;

/// Each holds at most `MAX_COMMANDS` commands. About two frames of a busy game.
pub(super) const MAX_FLIGHTS: usize = 256;
const MAX_FLYING_BYTES: usize = 64 * 1024 * 1024;

pub(super) struct Flight {
    reply: Submitted,
    ids: HashSet<u32>,
    upload_bytes: usize,
    /// The context whose drawing buffer this publishes.
    pub(super) frame: Option<u32>,
}

impl Contexts {
    pub(super) fn submit_pending(&mut self) {
        // Apply known loss before taking the next list: remove() deletes unsent work
        // for lost IDs while preserving the order of every surviving context.
        self.reap_pending(false);
        let upload_bytes = self.pending.upload_bytes();
        let commands = self.pending.take();
        if commands.is_empty() {
            return;
        }
        let ids = commands
            .iter()
            .flat_map(command_batch::contexts)
            .copied()
            .collect();
        self.send(Operation::Batch(commands), ids, upload_bytes);
    }

    /// Queue an operation whose reply only names lost contexts.
    pub(super) fn send(&mut self, operation: Operation, ids: HashSet<u32>, upload_bytes: usize) {
        while !self.admits(upload_bytes) {
            self.wait_for_first();
        }
        let frame = match operation {
            Operation::GpuFrame(id) => Some(id),
            _ => None,
        };
        match submit(operation) {
            Some(reply) => self.inflight.push_back(Flight {
                reply,
                ids,
                upload_bytes,
                frame,
            }),
            None => self.apply_batch_reply(None, ids),
        }
    }

    /// Whether the waiting commands can be sent without waiting for earlier ones.
    pub(super) fn has_room(&self) -> bool {
        self.admits(self.pending.upload_bytes())
    }

    fn admits(&self, upload_bytes: usize) -> bool {
        self.inflight.is_empty()
            || (self.inflight.len() < MAX_FLIGHTS
                && self.uploads_in_flight() + upload_bytes <= MAX_FLYING_BYTES)
    }

    fn uploads_in_flight(&self) -> usize {
        self.inflight.iter().map(|flight| flight.upload_bytes).sum()
    }

    pub(super) fn flush_pending(&mut self) {
        self.submit_pending();
        self.reap_pending(true);
    }

    /// Apply the replies that have arrived, or with `wait` every outstanding one.
    pub(super) fn reap_pending(&mut self, wait: bool) {
        while let Some(flight) = self.inflight.front() {
            if wait {
                self.wait_for_first();
                continue;
            }
            let Some(reply) = flight.reply.poll() else {
                return;
            };
            self.finish_first(reply);
        }
    }

    pub(super) fn wait_for_first(&mut self) {
        if let Some(flight) = self.inflight.front() {
            let reply = flight.reply.wait();
            self.finish_first(reply);
        }
    }

    fn finish_first(&mut self, reply: Option<Reply>) {
        let Some(flight) = self.inflight.pop_front() else {
            return;
        };
        // The owner starts a batch only after the one before it.
        if let Some(next) = self.inflight.front_mut() {
            next.reply.begin();
        }
        self.apply_batch_reply(reply, flight.ids);
    }

    fn apply_batch_reply(&mut self, reply: Option<Reply>, ids: HashSet<u32>) {
        let lost = match reply {
            Some(Reply::Batch(lost)) => lost,
            Some(Reply::GpuFrame(frame)) => {
                if let Some(&id) = ids.iter().next() {
                    self.frames.arrived(id, frame);
                }
                return;
            }
            Some(Reply::TaskBoundary(lost, news)) => {
                self.fences.arrived(news);
                lost
            }
            // A lost owner/reply cannot leave handles admitted as live. Only
            // the submitting realm's IDs are retired, never a peer registry.
            _ => ids.iter().copied().collect(),
        };
        for id in lost {
            if ids.contains(&id) {
                self.remove(id);
            }
        }
    }
}

#[cfg(test)]
mod tests;
