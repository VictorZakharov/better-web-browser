//! Published frames. The page asks for one and goes on; its reply is picked up a frame later.
use super::*;
use crate::GpuFrameExport;

/// The page may be this many frames ahead of the native owner.
const MAX_WAITING: usize = 1;

#[derive(Default)]
pub(super) struct Frames {
    /// Contexts that publish frames, with the last reply not picked up yet.
    replies: HashMap<u32, Option<Result<GpuFrameExport, String>>>,
}

impl Frames {
    pub(super) fn arrived(&mut self, id: u32, frame: Result<GpuFrameExport, String>) {
        // A context that has since changed to bitmaps has no entry.
        if let Some(reply) = self.replies.get_mut(&id) {
            *reply = Some(frame);
        }
    }

    pub(super) fn forget(&mut self, id: u32) {
        self.replies.remove(&id);
    }

    pub(super) fn clear(&mut self) {
        self.replies.clear();
    }
}

impl Contexts {
    /// Publish what the context has drawn, if `dirty`, and take the newest finished frame.
    ///
    /// `submitted` says that the drawing buffer is on its way. The owner clears it behind the
    /// frame, or tries again when asked after a reply that is still `pending`.
    pub fn gpu_frame(&mut self, id: u32, dirty: bool) -> Result<GpuFrameExport, String> {
        self.submit_pending();
        if !self.live.contains(&id) {
            return Err("GPU Canvas owner is unavailable".into());
        }
        // The first reply tells whether frames can be shared at all, so it is waited for.
        let first = !self.frames.replies.contains_key(&id);
        if first {
            self.frames.replies.insert(id, None);
        }
        let mut reply = self.take_reply(id)?;
        let unfinished = reply.as_ref().is_some_and(|reply| reply.pending);
        if first || dirty || unfinished {
            self.send(Operation::GpuFrame(id), HashSet::from([id]), 0);
        }
        while self.waiting_frames(id) > if first { 0 } else { MAX_WAITING } {
            self.wait_for_first();
        }
        if let Some(newer) = self.take_reply(id)? {
            reply = Some(newer);
        }
        if !self.live.contains(&id) {
            return Err("GPU Canvas owner is unavailable".into());
        }
        let waiting = self.waiting_frames(id) > 0;
        if reply.as_ref().is_some_and(|reply| !reply.supported) {
            self.frames.forget(id);
            return Ok(GpuFrameExport::default());
        }
        let reply = reply.unwrap_or_default();
        if reply.pending && !waiting {
            // Keep the fact for the next call, which asks the owner again.
            self.frames.arrived(
                id,
                Ok(GpuFrameExport {
                    pending: true,
                    supported: true,
                    ..Default::default()
                }),
            );
        }
        Ok(GpuFrameExport {
            frame: reply.frame,
            pending: waiting || reply.pending,
            submitted: if first { reply.submitted } else { dirty },
            supported: true,
        })
    }

    fn take_reply(&mut self, id: u32) -> Result<Option<GpuFrameExport>, String> {
        match self.frames.replies.get_mut(&id).and_then(Option::take) {
            None => Ok(None),
            Some(Ok(reply)) => Ok(Some(reply)),
            Some(Err(error)) => {
                self.frames.forget(id);
                Err(error)
            }
        }
    }

    fn waiting_frames(&self, id: u32) -> usize {
        self.inflight
            .iter()
            .filter(|flight| flight.frame == Some(id))
            .count()
    }
}

#[cfg(test)]
mod tests;
