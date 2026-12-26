//! Bounded browser-to-renderer input delivery and deferred History retry.

use super::*;
use crate::windows_app::renderer_input_queue::{KeyboardAdmission, PendingRendererInputs};
use better_web_browser::limits::MAX_QUEUED_BROWSER_COMMANDS;
use better_web_browser::renderer_protocol::DocumentId;

/// The queues an input reports to once it leaves the browser.
#[derive(Clone, Copy)]
struct InputKeys {
    pointer_move: Option<(DocumentId, u64)>,
    scroll: Option<(DocumentId, u64)>,
    wheel: Option<(DocumentId, u64)>,
}

impl InputKeys {
    fn of(input: &DocumentInput) -> Self {
        Self {
            pointer_move: PendingRendererInputs::move_key(input),
            scroll: PendingRendererInputs::scroll_key(input),
            wheel: match input {
                DocumentInput::Wheel(wheel) => Some((wheel.document, wheel.sequence)),
                _ => None,
            },
        }
    }
}

enum InputDelivery {
    /// The front input was sent or belonged to a retired document.
    MadeRoom,
    /// Nothing can be sent now.
    Waiting,
    /// The tab is gone or its page engine failed.
    Ended,
}

impl BrowserState {
    pub(in crate::windows_app) fn submit_renderer_input(&mut self, input: DocumentInput) -> bool {
        if let Err(error) = input.validate() {
            unsafe {
                self.contain_page_engine_failure(
                    self.id,
                    format!("invalid document input: {error}"),
                );
            }
            return false;
        }
        let keyboard = KeyboardAdmission::from_input(&input);
        if !self
            .pending_renderer_inputs
            .can_accept_keyboard(keyboard.as_ref())
        {
            unsafe {
                self.set_status(
                    "Too many held keys; this press was not accepted. Release a key and try again.",
                );
            }
            return false;
        }
        if let DocumentInput::Wheel(wheel) = &input
            && self.navigation.owns_document(wheel.document)
        {
            unsafe { self.observe_native_wheel(wheel.sequence, wheel.delta_y) };
        }
        let keys = InputKeys::of(&input);
        // The broker discards inputs for documents that are not active yet.
        // Continuous inputs sent there cannot supply a completion signal.
        if keys
            .pointer_move
            .or(keys.scroll)
            .is_some_and(|(document, _)| {
                self.renderer_revision == 0 || !self.navigation.owns_document(document)
            })
        {
            return false;
        }
        match self.send_renderer_input(input) {
            Ok(None) => {
                if let Some((document, sequence)) = keys.wheel {
                    self.record_benchmark_wheel_sent(document, sequence);
                }
                self.pending_renderer_inputs.note_direct_keyboard(keyboard);
                self.pending_renderer_inputs.note_sent(keys.pointer_move);
                self.pending_renderer_inputs.note_scroll_sent(keys.scroll);
                self.note_renderer_input_activity();
                true
            }
            Ok(Some(input)) => self.hold_renderer_input(input, keys.wheel),
            Err(error) => {
                unsafe {
                    self.contain_page_engine_failure(
                        self.id,
                        format!("could not deliver document input: {error}"),
                    );
                }
                false
            }
        }
    }

    /// Sends the input now if nothing waits before it. Returns it when it has to be queued.
    fn send_renderer_input(
        &mut self,
        input: DocumentInput,
    ) -> Result<Option<DocumentInput>, String> {
        if !self.pending_renderer_inputs.is_empty()
            || !self.pending_renderer_inputs.can_send(&input)
        {
            return Ok(Some(input));
        }
        self.renderer_session
            .as_ref()
            .ok_or_else(|| "renderer session is unavailable".to_string())
            .and_then(|session| session.try_send_input_retained(input))
    }

    fn hold_renderer_input(
        &mut self,
        input: DocumentInput,
        wheel_key: Option<(DocumentId, u64)>,
    ) -> bool {
        match self.pending_renderer_inputs.enqueue(input) {
            result @ (QueueResult::Queued
            | QueueResult::Coalesced
            | QueueResult::WheelCoalesced(_)) => {
                if let (QueueResult::WheelCoalesced(retired), Some((document, sequence))) =
                    (result, wheel_key)
                {
                    // The retired sequence will never be acknowledged; its native
                    // preapplied distance is reconciled by the merged verdict.
                    self.wheel_gesture.coalesce(retired, sequence);
                    self.record_benchmark_wheel_coalesced(document, retired);
                }
                self.note_renderer_input_activity();
                if wheel_key.is_some() {
                    unsafe { self.flush_renderer_inputs_for(self.id) };
                }
                true
            }
            QueueResult::Full => {
                self.note_renderer_input_activity();
                unsafe {
                    self.set_status("Renderer is busy; this input was not accepted. Try again.");
                }
                false
            }
        }
    }

    fn note_renderer_input_activity(&mut self) {
        self.renderer_input_poll_budget = RENDERER_INPUT_POLL_BUDGET;
        unsafe { self.ensure_renderer_monitoring() };
    }

    pub(in crate::windows_app) unsafe fn flush_renderer_inputs_for(&mut self, id: TabId) {
        let mut made_room = false;
        for _ in 0..MAX_QUEUED_BROWSER_COMMANDS {
            match self.deliver_next_input(id) {
                InputDelivery::MadeRoom => made_room = true,
                InputDelivery::Waiting => break,
                InputDelivery::Ended => return,
            }
        }
        if let Some(tab) = self.tabs.get_mut(id)
            && !tab.pending_renderer_inputs.is_empty()
        {
            tab.renderer_input_poll_budget = RENDERER_INPUT_POLL_BUDGET;
        }
        // A queued History delta can have failed admission while this input queue was full.
        // Silent inputs need not produce renderer reports, so retry when draining makes room.
        if self
            .tabs
            .get_mut(id)
            .is_some_and(|tab| should_retry_deferred_history(made_room, &tab.history_traversals))
        {
            self.process_for_tab(id, |state| {
                if let Some(document) = state.navigation.active_document() {
                    state.acknowledge_history_traversal(document, None);
                }
            });
        }
    }

    unsafe fn deliver_next_input(&mut self, id: TabId) -> InputDelivery {
        let Some(tab) = self.tabs.get_mut(id) else {
            return InputDelivery::Ended;
        };
        let Some(input) = tab.pending_renderer_inputs.pop_front() else {
            return InputDelivery::Waiting;
        };
        let (document, sequence) = (input.document(), input.sequence());
        if !tab.navigation.owns_document(document) {
            tab.pending_renderer_inputs
                .note_delivered(document, sequence);
            return InputDelivery::MadeRoom;
        }
        let keys = InputKeys::of(&input);
        let result = tab
            .renderer_session
            .as_ref()
            .ok_or_else(|| "renderer session is unavailable".to_string())
            .and_then(|session| session.try_send_input_retained(input));
        match result {
            Ok(None) => {
                tab.pending_renderer_inputs
                    .note_delivered(document, sequence);
                tab.pending_renderer_inputs.note_sent(keys.pointer_move);
                tab.pending_renderer_inputs.note_scroll_sent(keys.scroll);
                if id == self.tabs.active_id()
                    && let Some((document, sequence)) = keys.wheel
                {
                    self.record_benchmark_wheel_sent(document, sequence);
                }
                InputDelivery::MadeRoom
            }
            Ok(Some(input)) => {
                tab.pending_renderer_inputs.restore_front(input);
                tab.renderer_input_poll_budget = RENDERER_INPUT_POLL_BUDGET;
                InputDelivery::Waiting
            }
            Err(error) => {
                self.contain_page_engine_failure(
                    id,
                    format!("could not deliver document input: {error}"),
                );
                InputDelivery::Ended
            }
        }
    }
}

fn should_retry_deferred_history(
    made_room: bool,
    queue: &crate::windows_app::tab_state::HistoryTraversalQueue,
) -> bool {
    made_room && queue.in_flight.is_none() && !queue.deferred.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows_app::tab_state::HistoryTraversalQueue;

    #[test]
    fn deferred_history_waits_for_input_room_and_no_inflight_step() {
        let mut queue = HistoryTraversalQueue::default();
        queue.deferred.push_back(-1);
        assert!(!should_retry_deferred_history(false, &queue));
        assert!(should_retry_deferred_history(true, &queue));
        queue.in_flight = Some((
            better_web_browser::renderer_protocol::DocumentId::new(1).unwrap(),
            7,
        ));
        assert!(!should_retry_deferred_history(true, &queue));
        queue.clear();
        assert!(!should_retry_deferred_history(true, &queue));
    }
}
