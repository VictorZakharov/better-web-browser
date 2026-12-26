use super::event_routing::{EventOutcome, RendererEventSource};
use super::*;
use crate::windows_app::navigation_transaction::PresentationDeadline;
use better_web_browser::renderer_process::{RendererEvent, RendererState};

/// One session's state and output, read together so neither can overtake the other.
struct RendererPoll {
    title: String,
    snapshot: RendererSnapshot,
    events: Vec<RendererEvent>,
    remaining: bool,
}

impl BrowserState {
    pub(super) unsafe fn enforce_first_presentation_deadline(&mut self, id: TabId) {
        let action = self
            .tabs
            .get_mut(id)
            .and_then(|tab| tab.navigation.deadline(Instant::now()));
        match action {
            Some(PresentationDeadline::Retry) => {
                if self.tabs.active_id() == id {
                    self.set_status("Renderer did not present the document; retrying once …");
                }
                self.replace_renderer_for_navigation(id);
                self.start_renderer_for(id);
                self.ensure_renderer_monitoring();
            }
            Some(PresentationDeadline::Failed) => self.contain_page_engine_failure(
                id,
                "renderer did not produce a first presentation after a clean retry".into(),
            ),
            None => {}
        }
    }

    pub(super) unsafe fn poll_renderer(&mut self, id: TabId) {
        self.deliver_pending_renderer_input(id);
        let Some(RendererPoll {
            title,
            snapshot,
            events,
            remaining,
        }) = self.take_renderer_poll(id)
        else {
            return;
        };
        if let Some(tab) = self.tabs.get_mut(id) {
            tab.last_renderer_snapshot = Some(snapshot.clone());
        }
        let session_id = snapshot.session_id;
        // Preserve FIFO delivery before acting on a terminal diagnostic snapshot.
        let exit = snapshot.exit.clone().filter(|_| !remaining);
        self.update_renderer_status(id, &title, |status| {
            status.phase = match snapshot.state {
                RendererState::Running => RendererLifecyclePhase::Running,
                RendererState::Unresponsive => RendererLifecyclePhase::Unresponsive,
                RendererState::Exited => RendererLifecyclePhase::Exited,
            };
            status.snapshot = Some(snapshot);
        });

        let source = RendererEventSource {
            tab: id,
            session: session_id,
            title: &title,
        };
        let exit = self.apply_renderer_events(&source, events, exit);

        let Some(remaining) = self.finish_renderer_event_turn(id, session_id) else {
            // Navigation or error handling may have replaced the session while
            // consuming this batch. Neither re-arm nor apply its exit to the new one.
            return;
        };

        if !remaining && let Some(exit) = exit {
            self.finish_renderer_exit(id, &title, exit);
        }
    }

    unsafe fn deliver_pending_renderer_input(&mut self, id: TabId) {
        if let Err(error) = self.pump_broadcast_deliveries(id) {
            self.contain_page_engine_failure(id, error);
        }
        if let Err(error) = self.pump_storage_updates(id) {
            self.contain_page_engine_failure(id, error);
        }
        self.flush_renderer_inputs_for(id);
        if let Some(tab) = self.tabs.get_mut(id) {
            tab.renderer_input_poll_budget = tab.renderer_input_poll_budget.saturating_sub(1);
        }
    }

    /// Applies one bounded turn of events. Returns the exit to act on once the turn is over,
    /// or `None` while deferred events still precede it.
    unsafe fn apply_renderer_events(
        &mut self,
        source: &RendererEventSource<'_>,
        events: Vec<RendererEvent>,
        mut exit: Option<RendererExit>,
    ) -> Option<RendererExit> {
        let mut events = events.into_iter().peekable();
        let turn = super::turn_budget::RendererTurnBudget::new(Instant::now());
        while let Some(event) = events.next() {
            match self.apply_renderer_event(source, event, &mut events) {
                EventOutcome::Applied => {}
                EventOutcome::Exited(renderer_exit) => exit = Some(renderer_exit),
                EventOutcome::TurnDeferred => return None,
            }
            if turn.should_yield(
                events.peek().is_some(),
                Instant::now(),
                crate::windows_app::message_pump::input_is_waiting,
            ) {
                self.defer_renderer_event_turn(source.tab, source.session, events);
                // A diagnostic terminal snapshot cannot overtake deferred FIFO
                // output, including its original terminal event.
                return None;
            }
        }
        exit
    }

    fn take_renderer_poll(&mut self, id: TabId) -> Option<RendererPoll> {
        let tab = self.tabs.get_mut(id)?;
        let session = tab.renderer_session.as_ref()?;
        let snapshot = session.snapshot();
        let events = if tab.deferred_renderer_events.is_empty() {
            super::event_batch::collect(|accepts| session.try_event_if(accepts).ok().flatten())
        } else {
            tab.deferred_renderer_events.drain(..).collect()
        };
        Some(RendererPoll {
            title: tab.title.clone(),
            snapshot,
            events,
            remaining: session.pending_events() > 0,
        })
    }
}
