//! Takes turns between the tasks of a document and those of its child documents.
use super::*;

impl ChildRuntimes {
    /// The child whose turn it is. `None` on every other call, which leaves the turn to this
    /// document.
    fn take_ready_child(&mut self) -> Option<NodeId> {
        self.prefer_child = !self.prefer_child;
        if !self.prefer_child {
            return None;
        }
        let mut ready: Vec<_> = self
            .children
            .iter_mut()
            .filter_map(|(id, child)| {
                (child.next_timer_delay() == Some(Duration::ZERO)
                    || child.has_ready_dynamic_scripts()
                    || self.documents.get(id).is_some_and(FrameDocument::runnable))
                .then_some(*id)
            })
            .collect();
        ready.sort();
        let id = ready
            .iter()
            .copied()
            .find(|id| Some(*id) > self.last_child)
            .or_else(|| ready.first().copied())?;
        self.last_child = Some(id);
        Some(id)
    }

    fn advance_child(&mut self, id: NodeId) -> Option<ScriptOutcome> {
        let child = self.children.get_mut(&id)?;
        let document = self
            .documents
            .get_mut(&id)
            .filter(|document| document.runnable());
        Some(match document {
            Some(document) => document.advance(child),
            None => child.advance_time(Duration::ZERO, 1),
        })
    }
}

impl ScriptRuntime {
    pub(in crate::engine::script::runtime) fn advance_child_task(
        &mut self,
    ) -> Option<ScriptOutcome> {
        if self.frames.as_ref()?.navigations.front().is_some() {
            return Some(self.advance_frame_navigation());
        }
        if let Some((parent, target)) = self.context.as_ref()?.frame_load(true) {
            return self.deliver_frame_load(parent, target);
        }
        let frames = self.frames.as_mut()?;
        let id = frames.take_ready_child()?;
        let outcome = frames.advance_child(id)?;
        let size =
            (frames.documents.get_mut(&id)).and_then(|document| document.natural_size.take());
        if let (Some(size), Some(context)) = (size, self.context.as_ref()) {
            context.size_frame_object(id, size);
        }
        if let Err(error) = self.restart_frame_encoding(id) {
            self.host.borrow_mut().diagnose(error);
        }
        Some(self.collect_frame_result(id, outcome))
    }

    fn deliver_frame_load(&mut self, parent: NodeId, target: NodeRef) -> Option<ScriptOutcome> {
        let event = UserInputEvent::Simple {
            target,
            event_type: "load",
            bubbles: false,
            cancelable: false,
        };
        if parent == self.host.borrow().document.id() {
            return Some(self.dispatch_user_input(event).outcome);
        }
        let outcome = self
            .frames
            .as_mut()?
            .children
            .get_mut(&parent)?
            .dispatch_user_input(event)
            .outcome;
        Some(self.collect_frame_result(parent, outcome))
    }
}
