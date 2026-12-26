//! Event-loop-friendly script Fetch lifecycle and response-stream delivery.

use super::super::fetch::{
    into_fetch_error, into_fetch_head_result, script_api_request, script_beacon_request,
};
use super::super::reporting::{micros, runtime_report};
use super::super::{AdvanceResult, DocumentRuntime};
use crate::engine::{ScriptFetchAction, ScriptFetchEvent, ScriptOutcome, StyleRefreshStats};
use crate::renderer_process::child::connection::{ChildConnection, ScriptFetchDelivery};
use crate::renderer_protocol::{
    DatabaseEvent, PageLoadReport, RendererFetchRequest, RendererRuntimeUpdate, SpeechEvent,
    SpeechRequest, SpeechUpdate, WebSocketEvent, WebSocketEventKind,
};
use std::collections::HashSet;
use std::time::{Duration, Instant};

mod survivable;

type ScriptFetchRequests = (Vec<RendererFetchRequest>, Vec<(u64, u32)>);

impl DocumentRuntime {
    pub(in crate::renderer_process::child) fn start_pending_speech_requests(
        &mut self,
        connection: &mut ChildConnection,
    ) -> Result<(), String> {
        for action in std::mem::take(&mut self.pending_speech_requests) {
            connection.send_speech_request(SpeechRequest {
                document: self.id,
                utterance_id: action.utterance_id,
                action: action.action,
            })?;
        }
        Ok(())
    }

    pub(in crate::renderer_process::child) fn start_pending_fetches(
        &mut self,
        connection: &mut ChildConnection,
    ) -> Result<(), String> {
        self.start_pending_requests(connection)?;
        self.send_peer_socket_commands(connection)?;
        self.send_channel_commands(connection)?;
        let actions = std::mem::take(&mut self.pending_fetches);
        let aborted = self.abort_script_fetches(&actions, connection)?;
        let (requests, started) = self.script_fetch_requests(actions, &aborted, connection)?;
        if requests.is_empty() {
            return Ok(());
        }
        connection.start_streaming_fetch_batch(self.id, requests)?;
        self.active_script_fetches.extend(started);
        Ok(())
    }

    fn send_channel_commands(&mut self, connection: &mut ChildConnection) -> Result<(), String> {
        for action in std::mem::take(&mut self.pending_websockets) {
            connection.send_websocket_command(crate::renderer_protocol::WebSocketCommand {
                document: self.id,
                socket_id: u64::from(action.id),
                client: action.client,
                operation: action.operation,
            })?;
        }
        for action in std::mem::take(&mut self.pending_databases) {
            connection.send_database_command(crate::renderer_protocol::DatabaseCommand {
                document: self.id,
                request_id: u64::from(action.id),
                client: action.client,
                payload: action.payload,
            })?;
        }
        Ok(())
    }

    /// Aborts the active fetches that `actions` cancel, and returns all cancelled script IDs.
    fn abort_script_fetches(
        &mut self,
        actions: &[ScriptFetchAction],
        connection: &mut ChildConnection,
    ) -> Result<HashSet<u32>, String> {
        let aborted = actions
            .iter()
            .filter_map(|action| match action {
                ScriptFetchAction::Abort { id } => Some(*id),
                ScriptFetchAction::Start { .. }
                | ScriptFetchAction::Beacon { .. }
                | ScriptFetchAction::Consume { .. } => None,
            })
            .collect::<HashSet<_>>();

        let active_to_abort = self
            .active_script_fetches
            .iter()
            .filter_map(|(wire_id, script_id)| aborted.contains(script_id).then_some(*wire_id))
            .collect::<Vec<_>>();
        for wire_id in active_to_abort {
            connection.abort_fetch(self.id, wire_id)?;
            self.active_script_fetches.remove(&wire_id);
        }
        Ok(aborted)
    }

    /// Returns the requests to send, and the wire and script IDs of those that get a response.
    fn script_fetch_requests(
        &self,
        actions: Vec<ScriptFetchAction>,
        aborted: &HashSet<u32>,
        connection: &mut ChildConnection,
    ) -> Result<ScriptFetchRequests, String> {
        let mut requests = Vec::new();
        let mut started = Vec::new();
        for action in actions {
            if let ScriptFetchAction::Beacon { request } = action {
                let wire_id = connection.allocate_request_id();
                requests.push(script_beacon_request(wire_id, self.id, *request));
                continue;
            }
            if let ScriptFetchAction::Consume { id, total } = &action
                && let Some((&wire_id, _)) = self
                    .active_script_fetches
                    .iter()
                    .find(|(_, script)| **script == *id)
            {
                connection.consume_fetch(self.id, wire_id, *total)?;
            }
            if let ScriptFetchAction::Start { id, request } = action
                && !aborted.contains(&id)
            {
                let wire_id = connection.allocate_request_id();
                requests.push(script_api_request(wire_id, self.id, *request));
                started.push((wire_id, id));
            }
        }
        Ok((requests, started))
    }

    pub(in crate::renderer_process::child) fn deliver_script_fetch(
        &mut self,
        delivery: ScriptFetchDelivery,
        connection: &mut ChildConnection,
    ) -> Result<Option<AdvanceResult>, String> {
        let previous_timer_micros = self.next_timer_micros();
        if delivery.document() != self.id {
            return Ok(None);
        }
        let (request_id, event, terminal) = match delivery {
            ScriptFetchDelivery::Head { head, .. } => (
                head.request_id,
                ScriptFetchEvent::Head(into_fetch_head_result(head)),
                false,
            ),
            ScriptFetchDelivery::Chunk {
                request_id, bytes, ..
            } => (request_id, ScriptFetchEvent::Chunk(bytes), false),
            ScriptFetchDelivery::End { request_id, .. } => {
                (request_id, ScriptFetchEvent::End, true)
            }
            ScriptFetchDelivery::Abort {
                request_id, error, ..
            } => (
                request_id,
                ScriptFetchEvent::Abort(into_fetch_error(error)),
                true,
            ),
        };
        if self.workers.owns_fetch(request_id) {
            self.workers
                .deliver_fetch(request_id, event, connection, self.id)?;
            return Ok(None);
        }
        let Some(script_id) = self.active_script_fetches.get(&request_id).copied() else {
            return Ok(None);
        };
        if terminal {
            self.active_script_fetches.remove(&request_id);
        }

        let started = Instant::now();
        let outcome = if let Some(runtime) = self.script_runtime.as_mut() {
            // Fetch promise callbacks may insert several force-async scripts. Leave those queued
            // until the callback task returns so the document clock path can start one bounded
            // concurrent batch instead of blocking this browser-network delivery on each URL.
            runtime.deliver_fetch_event_with_loader(script_id, event, None)
        } else {
            ScriptOutcome::default()
        };
        self.complete_network_script_outcome(
            outcome,
            terminal,
            previous_timer_micros,
            started,
            connection,
        )
    }

    pub(in crate::renderer_process::child) fn deliver_websocket_event(
        &mut self,
        event: WebSocketEvent,
        connection: &mut ChildConnection,
    ) -> Result<Option<AdvanceResult>, String> {
        if event.document != self.id {
            return Ok(None);
        }
        let terminal = matches!(event.kind, WebSocketEventKind::Close { .. });
        let previous_timer_micros = self.next_timer_micros();
        let started = Instant::now();
        let outcome = self
            .script_runtime
            .as_mut()
            .map(|runtime| runtime.deliver_websocket_event(event))
            .unwrap_or_default();
        self.complete_network_script_outcome(
            outcome,
            terminal,
            previous_timer_micros,
            started,
            connection,
        )
    }

    pub(in crate::renderer_process::child) fn deliver_database_event(
        &mut self,
        event: DatabaseEvent,
        connection: &mut ChildConnection,
    ) -> Result<Option<AdvanceResult>, String> {
        if event.document != self.id {
            return Ok(None);
        }
        let previous_timer_micros = self.next_timer_micros();
        let started = Instant::now();
        let outcome = self
            .script_runtime
            .as_mut()
            .map(|runtime| runtime.deliver_database_event(event))
            .unwrap_or_default();
        self.complete_network_script_outcome(
            outcome,
            true,
            previous_timer_micros,
            started,
            connection,
        )
    }

    pub(in crate::renderer_process::child) fn deliver_speech_update(
        &mut self,
        update: SpeechUpdate,
        connection: &mut ChildConnection,
    ) -> Result<Option<AdvanceResult>, String> {
        if update.document != self.id {
            return Ok(None);
        }
        let terminal = matches!(
            update.event,
            SpeechEvent::Ended
                | SpeechEvent::Cancelled
                | SpeechEvent::Error(_)
                | SpeechEvent::Voices(_)
        );
        let previous_timer_micros = self.next_timer_micros();
        let started = Instant::now();
        let outcome = self
            .script_runtime
            .as_mut()
            .map(|runtime| runtime.deliver_speech_update(update))
            .unwrap_or_default();
        self.complete_network_script_outcome(
            outcome,
            terminal,
            previous_timer_micros,
            started,
            connection,
        )
    }

    pub(in crate::renderer_process::child::document) fn complete_network_script_outcome(
        &mut self,
        mut outcome: ScriptOutcome,
        terminal: bool,
        previous_timer_micros: Option<u64>,
        started: Instant,
        connection: &mut ChildConnection,
    ) -> Result<Option<AdvanceResult>, String> {
        self.admit_network_outcome(&mut outcome, connection)?;

        let script_time = started.elapsed();
        let needs_present = outcome.render_requested;
        let next_timer_micros = self.next_timer_micros();
        let reports_runtime_change = reports_runtime_change(&outcome);
        let (style, style_time, layout_time) = self.refresh_network_layout(&outcome, connection)?;
        let current_load = self.finish_load_report(PageLoadReport {
            script_micros: micros(script_time),
            style_micros: micros(style_time),
            layout_micros: micros(layout_time),
            ..PageLoadReport::default()
        });
        if !terminal
            && !needs_present
            && !reports_runtime_change
            && next_timer_micros == previous_timer_micros
        {
            // Network reads can produce thousands of chunks per second. A quiet callback changes
            // only renderer-owned stream state, so emitting one IPC runtime report per chunk can
            // fill the renderer's output pipe and starve heartbeats. Preserve its metrics and
            // flush them with the next observable or terminal network update.
            self.deferred_network_load =
                std::mem::take(&mut self.deferred_network_load).coalesce(current_load);
            return Ok(None);
        }
        let load = std::mem::take(&mut self.deferred_network_load).coalesce(current_load);
        if needs_present {
            self.presentation(outcome, style, load, connection, None)
                .map(Some)
        } else {
            Ok(Some(AdvanceResult::Runtime(Box::new(
                RendererRuntimeUpdate {
                    document: self.id,
                    clock_advanced: false,
                    runtime: runtime_report(
                        outcome,
                        self.script_runtime.is_some(),
                        self.media_runtime_report(),
                    ),
                    load,
                    next_timer_micros,
                },
            ))))
        }
    }

    fn admit_network_outcome(
        &mut self,
        outcome: &mut ScriptOutcome,
        connection: &mut ChildConnection,
    ) -> Result<(), String> {
        self.queue_script_requests(outcome);
        self.pending_worker_actions
            .append(&mut outcome.worker_actions);
        // Abort and chained Fetch actions produced by a network callback belong to the same
        // networking task. Submit them before accepting the next response chunk so cancellation
        // does not wait for an unrelated clock tick.
        // A callback can insert a meta CSP and start a request in the same task. The browser
        // owns network admission, so it must receive the policy before that request.
        connection.send_network_state_updates(self.id, outcome)?;
        self.start_pending_fetches(connection)?;
        // A FontFace URL load resolves from this networking task, not from a clock or input
        // task. Install its decoded face before deciding whether this callback needs layout.
        self.apply_font_actions(outcome);
        self.apply_graph_audio_actions(outcome, connection)?;
        connection.send_state_mutations(self.id, self.last_input_sequence, outcome)
    }

    /// Returns the style statistics and the time spent on style and on layout.
    fn refresh_network_layout(
        &mut self,
        outcome: &ScriptOutcome,
        connection: &mut ChildConnection,
    ) -> Result<(StyleRefreshStats, Duration, Duration), String> {
        let style_started = Instant::now();
        let style = if outcome.render_requested {
            self.refresh_checkpoint_styles(Some(&outcome.invalidation))
        } else {
            StyleRefreshStats::default()
        };
        let style_time = style_started.elapsed();
        self.start_presentational_preloads(connection)?;
        let layout_started = Instant::now();
        if outcome.render_requested
            && !self
                .page
                .invalidation_is_nonrendered(&outcome.invalidation, &style)
        {
            self.rebuild_layout();
        }
        Ok((style, style_time, layout_started.elapsed()))
    }
}

fn reports_runtime_change(outcome: &ScriptOutcome) -> bool {
    outcome.executed != 0
        || outcome.mutation_count != 0
        || !outcome.errors.is_empty()
        || !outcome.console.is_empty()
        || !outcome.diagnostics.is_empty()
        || outcome.navigation_url.is_some()
        || outcome.viewport_scroll_y.is_some()
        || outcome.viewport_wheel_delta_y != 0.0
        || !outcome.history_actions.is_empty()
        || outcome.runtime_stopped
        || !outcome.invalidation.is_empty()
}
