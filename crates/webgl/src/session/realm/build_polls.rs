//! `COMPLETION_STATUS_KHR` answered from the owner's last word instead of waiting for it.
//!
//! The query exists so that a page need not block on a compiler:
//! https://registry.khronos.org/webgl/extensions/KHR_parallel_shader_compile/
//! The owner may have a second of uploads and links queued before it reads the question, so a
//! poll leaves the question there, says "not yet", and the next poll finds the answer.
use super::*;
use crate::Command;

const COMPLETION_STATUS: i64 = 0x91b1;
/// More objects than this wait for the owner, as every other query does.
const LIMIT: usize = 1024;

#[derive(Default)]
pub(super) struct BuildPolls {
    /// The question under way for each context and object, with the build it asks about.
    asked: HashMap<(u32, i64), (i64, Submitted)>,
}

impl BuildPolls {
    pub(super) fn remove(&mut self, context: u32) {
        self.asked.retain(|(owner, _), _| *owner != context);
    }

    pub(super) fn clear(&mut self) {
        self.asked.clear();
    }
}

impl Contexts {
    /// Answers a completion query that names the build it asks about, which the bindings do once
    /// a compile or link was submitted. None: the caller has to wait for the owner.
    pub(super) fn poll_build(&mut self, id: u32, source: &str) -> Option<Value> {
        if !source.starts_with("{\"op\":\"getProgramParameter\"")
            && !source.starts_with("{\"op\":\"getShaderParameter\"")
        {
            return None;
        }
        let command = serde_json::from_str::<Command>(source).ok()?;
        let &[object, COMPLETION_STATUS, build] = &command.i[..] else {
            return None;
        };
        let key = (id, object);
        if let Some(answer) = self.answered_build(key, build) {
            return Some(answer);
        }
        if self.polls.asked.len() >= LIMIT {
            return None;
        }
        // The question has to follow the build, which may still be waiting here for room.
        if !self.has_room() {
            return Some(json!(false));
        }
        self.submit_pending();
        if !self.live.contains(&id) {
            return Some(json!({"lost":true}));
        }
        let Some(reply) = submit(Operation::Poll(id, source.into())) else {
            return Some(json!({"lost":true}));
        };
        self.polls.asked.insert(key, (build, reply));
        Some(json!(false))
    }

    /// The owner's word on a build it was asked about. None: ask, or ask again.
    fn answered_build(&mut self, key: (u32, i64), build: i64) -> Option<Value> {
        let (asked, reply) = self.polls.asked.get(&key)?;
        let mut answer = json!(false);
        // An answer about an earlier build says nothing about this one.
        if *asked == build {
            match reply.poll() {
                None => return Some(answer),
                Some(Some(Reply::Command(value))) => answer = value,
                // It waited too long behind other work: ask again.
                Some(_) => {}
            }
        }
        self.polls.asked.remove(&key);
        (answer != json!(false)).then_some(answer)
    }
}

#[cfg(test)]
mod tests;
