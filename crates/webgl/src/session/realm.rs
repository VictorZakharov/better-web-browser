//! Realm registry, leases and ordered submission; native objects remain on the owner.
use super::*;
use crate::{ApiVersion, Options, command_batch, sync_reply_cache};
mod build_polls;
mod frames;
mod local_replies;
pub(crate) use local_replies::FenceNews;
mod submission;
use submission::Flight;
#[cfg(test)]
mod pipeline_tests;
#[cfg(test)]
mod upload_tests;

#[derive(Default)]
pub struct Contexts {
    live: HashSet<u32>,
    leases: HashMap<u32, Arc<()>>,
    asynchronous: HashSet<u32>,
    sync_replies: sync_reply_cache::Cache,
    pending: command_batch::Pending,
    inflight: VecDeque<Flight>,
    fences: local_replies::Fences,
    polls: build_polls::BuildPolls,
    frames: frames::Frames,
    profiling: bool,
}
impl Contexts {
    pub fn paint_fallback(&mut self, id: u32) -> Result<Option<Bitmap>, String> {
        self.frames.forget(id);
        self.flush_pending();
        if !self.live.contains(&id) {
            return Err("GPU Canvas owner is unavailable".into());
        }
        match request(Operation::PaintFallback(id)).ok_or("GPU Canvas owner did not reply")? {
            Reply::PaintFallback(bitmap) => bitmap,
            _ => Err("GPU Canvas owner returned an invalid fallback reply".into()),
        }
    }
    pub fn set_profiling(&mut self, enabled: bool) {
        if self.profiling == enabled {
            return;
        }
        self.flush_pending();
        self.profiling = enabled;
        let ids: Vec<_> = self.live.iter().copied().collect();
        if !ids.is_empty()
            && !matches!(
                request(Operation::Profiling(ids.clone(), enabled)),
                Some(Reply::Profiling)
            )
        {
            for id in ids {
                self.remove(id);
            }
        }
    }
    pub fn resource_diagnostics(&mut self) -> Vec<String> {
        if self.live.is_empty() {
            return Vec::new();
        }
        self.flush_pending();
        let mut ids: Vec<_> = self.live.iter().copied().collect();
        ids.sort_unstable();
        match request(Operation::ResourceDiagnostics(ids)) {
            Some(Reply::ResourceDiagnostics(report)) => report,
            _ => vec!["WebGL resource diagnostics unavailable: native owner did not reply".into()],
        }
    }

    pub fn create(&mut self, width: u32, height: u32, options: &str) -> Option<u32> {
        self.flush_pending();
        if self.live.len() >= MAX_CONTEXTS || options.len() > 1024 {
            return None;
        }
        let api = serde_json::from_str::<Options>(options).ok()?.api;
        let lease = Arc::new(());
        let Reply::Created(Some(id)) = request(Operation::Create(
            width,
            height,
            options.into(),
            Arc::downgrade(&lease),
            self.profiling,
        ))?
        else {
            return None;
        };
        self.live.insert(id);
        self.leases.insert(id, lease);
        if api == ApiVersion::Two {
            self.asynchronous.insert(id);
        }
        Some(id)
    }
    pub fn remove(&mut self, id: u32) {
        self.pending.remove(id);
        self.sync_replies.remove(id);
        if self.live.remove(&id) {
            self.leases.remove(&id);
            self.asynchronous.remove(&id);
            self.fences.remove(id);
            self.polls.remove(id);
            self.frames.forget(id);
            retire(std::iter::once(id));
        }
    }
    pub fn clear(&mut self) {
        self.pending.clear();
        self.inflight.clear();
        self.sync_replies.clear();
        self.fences.clear();
        self.polls.clear();
        self.frames.clear();
        if self.live.is_empty() {
            return;
        }
        retire(self.live.drain());
        self.leases.clear();
        self.asynchronous.clear();
    }
    /// Called by the embedder only after an HTML task and its microtask checkpoint.
    /// Ordinary commands, presentation and nested checkpoints never publish results.
    pub fn complete_task(&mut self) {
        self.submit_pending();
        self.fences.publish();
        self.sync_replies.clear();
        if self.asynchronous.is_empty() {
            return;
        }
        // Later queries wait behind the boundary, so they see what it publishes.
        let ids = self.asynchronous.clone();
        self.send(
            Operation::TaskBoundary(ids.iter().copied().collect()),
            ids,
            0,
        );
        if self.fences.take_wait() {
            self.reap_pending(true);
            self.fences.publish();
        }
    }
    pub fn execute(&mut self, id: u32, command: &str, bytes: Option<&[u8]>) -> Value {
        self.execute_data(id, command, bytes.map(std::borrow::Cow::Borrowed))
    }
    pub fn execute_owned(&mut self, id: u32, command: &str, bytes: Option<Vec<u8>>) -> Value {
        self.execute_data(id, command, bytes.map(std::borrow::Cow::Owned))
    }
    /// Same bounded queue and observation barriers, without JSON encode/decode.
    /// A false reply means context loss, not a deferred ordinary GL error.
    pub fn execute_numeric(&mut self, id: u32, command: super::super::NumericCommand) -> bool {
        self.reap_pending(false);
        if !self.live.contains(&id) {
            return false;
        }
        self.sync_replies.remove(id);
        self.pending.push_numeric(id, command);
        if self.pending.full() {
            self.submit_pending();
        }
        self.live.contains(&id)
    }
    /// Queue a page's own batch. Returns its contexts that turned out to be lost.
    pub fn execute_packet(&mut self, packet: crate::numeric_packet::Packet) -> Vec<u32> {
        let ids: smallvec::SmallVec<[u32; 2]> = packet.contexts().into();
        if !self.pending.packet_fits(&packet) {
            self.submit_pending();
        } else {
            self.reap_pending(false);
        }
        if ids.iter().any(|id| self.live.contains(id)) {
            for id in &ids {
                self.sync_replies.remove(*id);
            }
            self.pending.push_packet(packet);
            if self.pending.full() {
                self.submit_pending();
            }
        }
        ids.into_iter()
            .filter(|id| !self.live.contains(id))
            .collect()
    }
    fn queue(&mut self, id: u32, command: &str) {
        self.sync_replies.remove(id);
        if !self.pending.upload_fits(command.len()) {
            self.submit_pending();
        }
        self.pending.push(id, command);
        // An author's flush asks for the work so far to start now.
        if self.pending.full() || command.starts_with("{\"op\":\"flush\"") {
            self.submit_pending();
        }
    }
    fn execute_data(
        &mut self,
        id: u32,
        command: &str,
        bytes: Option<std::borrow::Cow<'_, [u8]>>,
    ) -> Value {
        self.reap_pending(false);
        if !self.live.contains(&id) {
            return json!({"lost":true});
        }
        if let Some(payload) = bytes.as_ref()
            && command_batch::Pending::upload_candidate(command, payload.len())
        {
            return self.queue_upload(id, command, bytes.unwrap());
        }
        if bytes.is_none() {
            if command_batch::Pending::candidate(command) {
                self.queue(id, command);
                return self.reply_if_live(id, Value::Null);
            }
            if let Some(value) = self
                .answer_locally(id, command)
                .or_else(|| self.poll_build(id, command))
            {
                return value;
            }
        }
        self.flush_pending();
        if !self.live.contains(&id) {
            return json!({"lost":true});
        }
        self.wait_for_reply(id, command, bytes)
    }

    fn queue_upload(&mut self, id: u32, command: &str, bytes: std::borrow::Cow<'_, [u8]>) -> Value {
        if !self.pending.upload_fits(bytes.len()) {
            self.submit_pending();
        }
        // Submission can retire a lost owner before the next allocation.
        if !self.live.contains(&id) {
            return json!({"lost":true});
        }
        self.sync_replies.remove(id);
        self.pending.push_upload(id, command, bytes.into_owned());
        if self.pending.full() {
            self.submit_pending();
        }
        self.reply_if_live(id, Value::Null)
    }

    /// `value`, unless the context was lost on the way to it.
    fn reply_if_live(&self, id: u32, value: Value) -> Value {
        if self.live.contains(&id) {
            value
        } else {
            json!({"lost":true})
        }
    }

    /// Ask the owner, or repeat what it said before nothing else was submitted.
    fn wait_for_reply(
        &mut self,
        id: u32,
        command: &str,
        bytes: Option<std::borrow::Cow<'_, [u8]>>,
    ) -> Value {
        if command.starts_with("{\"op\":\"finish\"") {
            self.fences.note_wait();
        }
        // Reject before copying data into the bounded submission queue.
        let (serialized, bytes) = if command.len() > MAX_COMMAND_BYTES
            || bytes.as_ref().is_some_and(|b| b.len() > MAX_UPLOAD_BYTES)
        {
            (
                json!({"op":"bridgeError","i":[gl::OUT_OF_MEMORY]}).to_string(),
                None,
            )
        } else {
            if let Some(value) = self.sync_replies.get(id, command) {
                return value;
            }
            (command.into(), bytes.map(std::borrow::Cow::into_owned))
        };
        match request(Operation::Command(id, serialized, bytes)) {
            Some(Reply::Command(value)) => {
                self.sync_replies.record(id, command, &value);
                value
            }
            _ => {
                self.sync_replies.remove(id);
                json!({"lost":true})
            }
        }
    }
    pub fn read_pixels(&mut self, id: u32, command: &str, bytes: Option<&[u8]>) -> PixelReply {
        self.read_pixels_data(id, command, bytes.map(std::borrow::Cow::Borrowed))
    }

    pub fn read_pixels_owned(
        &mut self,
        id: u32,
        command: &str,
        bytes: Option<Vec<u8>>,
    ) -> PixelReply {
        self.read_pixels_data(id, command, bytes.map(std::borrow::Cow::Owned))
    }

    fn read_pixels_data(
        &mut self,
        id: u32,
        command: &str,
        bytes: Option<std::borrow::Cow<'_, [u8]>>,
    ) -> PixelReply {
        self.flush_pending();
        if !self.live.contains(&id) {
            return PixelReply::Lost;
        }
        if command.len() > 1024 || bytes.as_ref().is_some_and(|b| b.len() > MAX_UPLOAD_BYTES) {
            self.execute(id, r#"{"op":"bridgeError","i":[1285]}"#, None);
            return PixelReply::Error;
        }
        self.fences.note_wait();
        match request(Operation::Pixels(
            id,
            command.into(),
            bytes.map(std::borrow::Cow::into_owned),
        )) {
            Some(Reply::Pixels(value)) => {
                if matches!(value, PixelReply::Lost) {
                    self.sync_replies.remove(id);
                }
                value
            }
            _ => {
                self.sync_replies.remove(id);
                PixelReply::Lost
            }
        }
    }
    /// Unconverted pixels for dependent crates' tests; not a page-visible API.
    #[doc(hidden)]
    pub fn snapshot(&mut self, id: u32) -> Option<Bitmap> {
        self.snapshot_pixels(id, false)
    }
    pub fn canvas_snapshot(&mut self, id: u32) -> Option<Bitmap> {
        self.frames.forget(id);
        self.snapshot_pixels(id, true)
    }
    fn snapshot_pixels(&mut self, id: u32, straight_alpha: bool) -> Option<Bitmap> {
        self.flush_pending();
        if !self.live.contains(&id) {
            return None;
        }
        match request(Operation::Snapshot(id, straight_alpha)) {
            Some(Reply::Snapshot(bitmap)) => bitmap,
            _ => None,
        }
    }
}
impl Drop for Contexts {
    fn drop(&mut self) {
        self.clear();
    }
}
