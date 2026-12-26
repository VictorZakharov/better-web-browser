//! Commands whose reply the caller already knows, so they join the FIFO instead of
//! draining it: new object names, and fences whose state is published between tasks.
use super::*;
use crate::Command;

const CONDITION: i64 = 0x9117;
const STATUS: i64 = 0x9114;
const SIGNALED: u32 = 0x9119;
const UNSIGNALED: u32 = 0x9118;
const ALREADY_SIGNALED: u32 = 0x911a;
const TIMEOUT_EXPIRED: u32 = 0x911b;

/// Fences that finished, or could not be made, since the last task boundary.
#[derive(Default)]
pub(crate) struct FenceNews {
    pub signaled: Vec<u32>,
    pub refused: Vec<u32>,
}

#[derive(Default)]
pub(super) struct Fences {
    /// The context of each live fence, and whether this task may see it signaled.
    known: HashMap<u32, (u32, bool)>,
    /// Arrived during a task, which must not see a status change.
    /// https://registry.khronos.org/webgl/specs/latest/2.0/#5.14.11
    news: FenceNews,
    /// This task waited for the GPU, so its fences are done by the next one.
    waited: bool,
}

impl Fences {
    pub(super) fn arrived(&mut self, news: FenceNews) {
        self.news.signaled.extend(news.signaled);
        self.news.refused.extend(news.refused);
    }

    /// Show what arrived; called between tasks only.
    pub(super) fn publish(&mut self) {
        let news = std::mem::take(&mut self.news);
        for name in news.signaled {
            if let Some((_, signaled)) = self.known.get_mut(&name) {
                *signaled = true;
            }
        }
        // The native owner answers for a name that has no fence.
        for name in news.refused {
            self.known.remove(&name);
        }
    }

    pub(super) fn remove(&mut self, context: u32) {
        self.known.retain(|_, (owner, _)| *owner != context);
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn note_wait(&mut self) {
        self.waited = true;
    }

    /// Whether the next task expects to see a fence of this one signaled.
    pub(super) fn take_wait(&mut self) -> bool {
        std::mem::take(&mut self.waited) && self.known.values().any(|(_, signaled)| !signaled)
    }

    fn signaled(&self, context: u32, name: i64) -> Option<bool> {
        let (owner, signaled) = self.known.get(&u32::try_from(name).ok()?)?;
        (*owner == context).then_some(*signaled)
    }
}

/// Whether the serialized command names one that could be answered here.
fn may_answer(source: &str) -> bool {
    source.strip_prefix("{\"op\":\"").is_some_and(|name| {
        [
            "create",
            "fenceSync\"",
            "getSyncParameter\"",
            "clientWaitSync\"",
            "deleteSync\"",
            "deleteWebGl2Object\"",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix))
    })
}

/// Whether making this object can fail only for want of memory. The page then holds a name
/// without an object, whose use reports `INVALID_OPERATION` after the `OUT_OF_MEMORY` error.
fn creates(command: &Command, webgl2: bool) -> bool {
    if !command.f.is_empty() || !command.text.is_empty() {
        return false;
    }
    match command.op.as_str() {
        "createBuffer" | "createTexture" | "createFramebuffer" | "createRenderbuffer"
        | "createProgram" => command.i.is_empty(),
        "createShader" => matches!(
            command.i[..],
            [kind] if [gl::VERTEX_SHADER as i64, gl::FRAGMENT_SHADER as i64].contains(&kind)
        ),
        "createVertexArray" | "createSampler" | "createQuery" | "createTransformFeedback" => {
            webgl2 && command.i.is_empty()
        }
        "fenceSync" => webgl2 && command.i[..] == [CONDITION, 0],
        _ => false,
    }
}

impl Contexts {
    /// The reply to a command that need not wait, already queued if it has an effect.
    pub(super) fn answer_locally(&mut self, id: u32, source: &str) -> Option<Value> {
        if !may_answer(source) {
            return None;
        }
        let command = serde_json::from_str::<Command>(source).ok()?;
        let value = match (command.op.as_str(), &command.i[..]) {
            ("getSyncParameter", &[fence, STATUS]) => {
                let signaled = self.fences.signaled(id, fence)?;
                json!(if signaled { SIGNALED } else { UNSIGNALED })
            }
            ("clientWaitSync", &[fence, flags @ (0 | 1), 0]) => {
                self.wait_locally(id, fence, flags == 1)?
            }
            ("deleteSync", &[fence]) => {
                self.delete_fence(id, fence, source)?;
                Value::Null
            }
            ("deleteWebGl2Object", &[fence]) if command.text == "Sync" => {
                self.delete_fence(id, fence, source)?;
                json!(true)
            }
            _ => self.create_locally(id, &command, source)?,
        };
        Some(self.reply_if_live(id, value))
    }

    fn wait_locally(&mut self, id: u32, fence: i64, flush: bool) -> Option<Value> {
        let signaled = self.fences.signaled(id, fence)?;
        if flush && !signaled {
            self.queue(id, r#"{"op":"flush"}"#);
        }
        Some(json!(if signaled {
            ALREADY_SIGNALED
        } else {
            TIMEOUT_EXPIRED
        }))
    }

    fn delete_fence(&mut self, id: u32, fence: i64, source: &str) -> Option<()> {
        self.fences.signaled(id, fence)?;
        self.fences.known.remove(&u32::try_from(fence).ok()?);
        self.queue(id, source);
        Some(())
    }

    fn create_locally(&mut self, id: u32, command: &Command, source: &str) -> Option<Value> {
        if !creates(command, self.asynchronous.contains(&id)) {
            return None;
        }
        let name = crate::objects::next_browser_name().ok()?;
        if command.op == "fenceSync" {
            self.fences.known.insert(name, (id, false));
        }
        self.sync_replies.remove(id);
        self.pending.push_named(id, name, source);
        if self.pending.full() {
            self.submit_pending();
        }
        Some(json!(name))
    }
}

#[cfg(test)]
mod tests;
