//! A bounded queue of void batches per realm, plus one caller-side list.
//! Commands remain owned and FIFO; queries drain both. A slower owner holds the caller back
//! only once the queue is full, so script and driver work overlap within a frame.
//! Small owned uploads join that FIFO instead of forcing a thread round trip.
use super::*;

/// Each holds at most `MAX_COMMANDS` commands and `MAX_PENDING_BYTES` of uploads.
pub(super) const MAX_FLIGHTS: usize = 32;

pub(super) struct Flight {
    reply: Submitted,
    ids: HashSet<u32>,
}

impl Contexts {
    pub(super) fn submit_pending(&mut self) {
        // Apply known loss before taking the next list: remove() deletes unsent work
        // for lost IDs while preserving the order of every surviving context.
        self.reap_pending(false);
        let commands = self.pending.take();
        if commands.is_empty() {
            return;
        }
        let ids = commands.iter().map(|(id, _)| *id).collect();
        self.send(Operation::Batch(commands), ids);
    }

    /// Queue an operation whose reply only names lost contexts.
    pub(super) fn send(&mut self, operation: Operation, ids: HashSet<u32>) {
        while self.inflight.len() >= MAX_FLIGHTS {
            self.wait_for_first();
        }
        match submit(operation) {
            Some(reply) => self.inflight.push_back(Flight { reply, ids }),
            None => self.apply_batch_reply(None, ids),
        }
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

    fn wait_for_first(&mut self) {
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
