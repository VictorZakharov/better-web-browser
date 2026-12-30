//! Nonblocking work selection and rendering checkpoints for a retained document.
use super::*;

mod deadline;
mod diagnostics;
mod frame;
use super::resources::ResourceChanges;
use deadline::wake_micros;

/// How often a page with workers looks after their requests. Their messages wake it at once.
const WORKER_POLL_MICROS: u64 = 10_000;

/// What the tasks of one scheduler turn leave for its rendering checkpoint.
struct TurnTasks {
    outcome: ScriptOutcome,
    resources: ResourceChanges,
    media_changed: bool,
    scrolled: bool,
    script_time: Duration,
}

impl TurnTasks {
    fn changed_page(&self) -> bool {
        self.resources.render || self.media_changed || self.outcome.render_requested
    }
}

impl DocumentRuntime {
    pub(in crate::renderer_process::child) fn next_timer_micros(&mut self) -> Option<u64> {
        self.collect_document_stream_changes();
        if self.lifecycle == crate::renderer_protocol::DocumentLifecycle::Frozen {
            return None;
        }
        self.publish_document_load_readiness(
            self.resource_render_pending
                || self.resource_event_pending
                || self.pending_async_outcome.render_requested,
        );
        if self.has_immediate_work() {
            return Some(0);
        }
        let runtime_timer = self
            .script_runtime
            .as_mut()
            .and_then(ScriptRuntime::next_timer_delay)
            .map(wake_micros);
        let runtime_timer = if self.has_post_load_work() {
            Some(runtime_timer.unwrap_or(0).min(WORKER_POLL_MICROS))
        } else {
            runtime_timer
        };
        [
            runtime_timer,
            self.media_timer_micros(),
            self.peer_video_timer_micros(),
            self.has_pending_graph_audio().then_some(10_000),
            self.rendering_deadline(),
            self.image_decode_timer(),
            (!self.rendering_is_blocked())
                .then(|| self.color_paint.timer_micros())
                .flatten(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Whether a script task is due without the clock moving on.
    pub(in crate::renderer_process::child) fn has_due_script_task(&self) -> bool {
        self.script_runtime
            .as_ref()
            .is_some_and(|runtime| runtime.has_task_due_within(Duration::ZERO))
    }

    fn has_immediate_work(&mut self) -> bool {
        self.has_pending_geometry_observers()
            || (self.pending_viewport_scroll_event && !self.rendering_is_blocked())
            || (self.resource_render_pending && !self.rendering.frame_delayed)
            || self.resource_event_pending
            || (self.rendering.dirty
                && !self.rendering_is_blocked()
                && !self.rendering.frame_delayed)
    }

    fn has_pending_graph_audio(&self) -> bool {
        self.pending_graph_audio_chunk.is_some()
            || self.pending_graph_audio_start.is_some()
            || self.pending_graph_audio_close.is_some()
    }

    fn has_post_load_work(&self) -> bool {
        !self.pending_fetches.is_empty()
            || !self.pending_websockets.is_empty()
            || !self.pending_databases.is_empty()
            || !self.pending_speech_requests.is_empty()
            || !self.pending_notification_requests.is_empty()
            || !self.pending_protocol_handler_requests.is_empty()
            || !self.pending_permission_requests.is_empty()
            || !self.pending_geolocation_requests.is_empty()
            || !self.pending_media_device_requests.is_empty()
            || !self.pending_sensor_requests.is_empty()
            || !self.pending_clipboard_requests.is_empty()
            || !self.pending_credential_requests.is_empty()
            || !self.pending_device_requests.is_empty()
            || !self.pending_worker_actions.is_empty()
            || self.workers.has_work()
            || self.script_runtime.as_ref().is_some_and(|runtime| {
                runtime.has_runnable_dynamic_scripts() || runtime.has_peer_socket_actions()
            })
            || self
                .parser_scripts
                .has_ready_with_styles(!self.parser_stylesheets_pending())
            || self.parser_runnable()
    }

    pub(in crate::renderer_process::child) fn advance(
        &mut self,
        elapsed: Duration,
        max_callbacks: u32,
        connection: &mut ChildConnection,
    ) -> Result<AdvanceResult, String> {
        if self.lifecycle == crate::renderer_protocol::DocumentLifecycle::Frozen {
            return Ok(self.clock_update(
                ScriptOutcome::default(),
                PageLoadReport::default(),
                None,
            ));
        }
        match self.run_tasks(elapsed, max_callbacks, connection)? {
            Some(tasks) => self.render_turn(tasks, connection),
            None => Ok(AdvanceResult::EncodingRestart),
        }
    }

    /// Runs the ready tasks of one turn. `None` means that the encoding must restart.
    fn run_tasks(
        &mut self,
        elapsed: Duration,
        max_callbacks: u32,
        connection: &mut ChildConnection,
    ) -> Result<Option<TurnTasks>, String> {
        let mut outcome = self.begin_tasks();
        let resources = self.take_resource_changes(connection, &mut outcome)?;
        let async_script_started = Instant::now();
        if !self.run_parser_task(connection, &mut outcome)? {
            return Ok(None);
        }
        let mut script_time = async_script_started.elapsed();
        let document_url = self.page.source_url.clone();
        self.run_background_tasks(&document_url, connection, &mut outcome)?;

        // Earlier script/resource callbacks may have introduced new load-delaying resources.
        // Discover them at this checkpoint before permitting the later window-load task.
        self.publish_document_load_readiness(resources.render || outcome.render_requested);
        let scrolled = self.dispatch_pending_scroll(&mut outcome)?;
        script_time +=
            self.run_due_timers(elapsed, max_callbacks, scrolled, connection, &mut outcome)?;
        connection.send_network_state_updates(self.id, &mut outcome)?;
        let media_changed =
            self.admit_script_work(elapsed, &document_url, connection, &mut outcome)?;
        Ok(Some(TurnTasks {
            outcome,
            resources,
            media_changed,
            scrolled,
            script_time,
        }))
    }

    fn begin_tasks(&mut self) -> ScriptOutcome {
        self.color_paint.clock_advanced(Instant::now());
        self.resource_event_pending = false;
        self.collect_document_stream_changes();
        self.prepare_document_streams();
        let mut outcome = std::mem::take(&mut self.pending_async_outcome);
        // IntersectionObserver callbacks are tasks, unlike ResizeObserver's before-paint loop.
        if !self.rendering_is_blocked()
            && let Some(runtime) = self.script_runtime.as_mut()
            && runtime.has_intersection_task()
        {
            merge_outcome(
                &mut outcome,
                runtime.notify_intersection_observers(),
                self.page.dom.document.id(),
            );
        }
        outcome
    }

    fn take_resource_changes(
        &mut self,
        connection: &mut ChildConnection,
        outcome: &mut ScriptOutcome,
    ) -> Result<ResourceChanges, String> {
        let mut resources = ResourceChanges {
            render: std::mem::take(&mut self.resource_render_pending),
            style: std::mem::take(&mut self.resource_style_refresh_pending),
            non_style: std::mem::take(&mut self.resource_non_style_render_pending),
        };
        if let Some(changes) = self.finish_ready_resource_preloads(connection)? {
            resources.render |= changes.render;
            resources.style |= changes.style;
            resources.non_style |= changes.non_style;
        }
        merge_outcome(
            outcome,
            std::mem::take(&mut self.pending_async_outcome),
            self.page.dom.document.id(),
        );
        if resources.render {
            self.text.borrow_mut().register_web_fonts(&self.page.fonts);
            self.sync_script_layout_page();
        }
        Ok(resources)
    }

    /// Returns false when the parser found that the encoding must restart.
    fn run_parser_task(
        &mut self,
        connection: &mut ChildConnection,
        outcome: &mut ScriptOutcome,
    ) -> Result<bool, String> {
        connection.report_renderer_task_stage(format!(
            "checking deferred scripts for {}",
            self.page.source_url
        ))?;
        self.advance_parser(connection, outcome)?;
        if self.encoding_restart_pending() {
            connection.send_state_mutations(self.id, self.last_input_sequence, outcome)?;
            return Ok(false);
        }
        self.execute_pending_parser_script(connection, outcome)?;
        Ok(true)
    }

    /// Starts queued fetches, drives workers and admits arrived dynamic scripts.
    fn run_background_tasks(
        &mut self,
        document_url: &str,
        connection: &mut ChildConnection,
        outcome: &mut ScriptOutcome,
    ) -> Result<(), String> {
        connection.send_network_state_updates(self.id, outcome)?;
        self.start_pending_fetches(connection)?;
        let worker_actions = std::mem::take(&mut self.pending_worker_actions);
        connection
            .report_renderer_task_stage(format!("driving workers for {}", self.page.source_url))?;
        self.drive_workers(worker_actions, document_url, connection, outcome)?;

        connection.send_network_state_updates(self.id, outcome)?;
        self.start_dynamic_script_fetches(connection)?;
        self.finish_ready_dynamic_scripts(connection)
    }

    fn drive_workers(
        &mut self,
        actions: Vec<ScriptWorkerAction>,
        document_url: &str,
        connection: &mut ChildConnection,
        outcome: &mut ScriptOutcome,
    ) -> Result<(), String> {
        self.workers.drive(
            actions,
            workers::WorkerDriveContext {
                connection,
                document: self.id,
                document_url,
                runtime: &mut self.script_runtime,
                document_root: self.page.dom.document.id(),
                outcome,
            },
        )?;
        Ok(())
    }

    fn dispatch_pending_scroll(&mut self, outcome: &mut ScriptOutcome) -> Result<bool, String> {
        let scroll_event =
            !self.rendering_is_blocked() && std::mem::take(&mut self.pending_viewport_scroll_event);
        if scroll_event {
            let (x, y) = self.page.dom.document.scroll_offset.get();
            let result =
                self.dispatch_user_input(crate::engine::UserInputEvent::Scroll { x, y })?;
            merge_outcome(outcome, result.outcome, self.page.dom.document.id());
        }
        Ok(scroll_event)
    }

    /// Returns the time spent in due timers and their promise jobs.
    fn run_due_timers(
        &mut self,
        elapsed: Duration,
        max_callbacks: u32,
        scroll_event: bool,
        connection: &mut ChildConnection,
        outcome: &mut ScriptOutcome,
    ) -> Result<Duration, String> {
        let Some(runtime) = self.script_runtime.as_mut() else {
            return Ok(Duration::ZERO);
        };
        let document_root = self.page.dom.document.id();
        connection.report_renderer_task_stage(format!(
            "settling timers and promise jobs for {}",
            self.page.source_url
        ))?;
        let timer_started = Instant::now();
        let callback_limit = max_callbacks.min(MAX_POST_LOAD_TIMER_CALLBACKS as u32) as usize;
        let timed = if scroll_event {
            // The scroll dispatch and its microtask checkpoint used this task's
            // author-script opportunity. Keep the clock current, then yield to input.
            runtime.elapse_time(elapsed);
            ScriptOutcome::default()
        } else if runtime.has_ready_dynamic_scripts() && !runtime.has_ready_document_task() {
            advance_dynamic_script_slice(runtime, document_root, elapsed, callback_limit)
        } else {
            let document_url = self.page.source_url.clone();
            let mut reporter = |stage: &str| {
                let _ =
                    connection.report_renderer_task_stage(format!("{stage} for {document_url}"));
            };
            runtime.advance_time_with_loader_and_stage_reporter(
                elapsed,
                callback_limit,
                None,
                Some(&mut reporter),
            )
        };
        let script_time = timer_started.elapsed();
        merge_outcome(outcome, timed, self.page.dom.document.id());
        Ok(script_time)
    }

    /// Admits what the scripts of this turn asked for. Returns whether media changed the page.
    fn admit_script_work(
        &mut self,
        elapsed: Duration,
        document_url: &str,
        connection: &mut ChildConnection,
        outcome: &mut ScriptOutcome,
    ) -> Result<bool, String> {
        self.queue_script_requests(outcome);
        self.start_dynamic_script_fetches(connection)?;
        let worker_actions = std::mem::take(&mut outcome.worker_actions);
        connection.report_renderer_task_stage(format!(
            "driving post-script workers for {}",
            self.page.source_url
        ))?;
        self.drive_workers(worker_actions, document_url, connection, outcome)?;
        connection.send_policy_updates(self.id, outcome)?;
        self.queue_script_requests(outcome);
        self.apply_media_actions(outcome, connection)?;
        self.apply_graph_audio_actions(outcome, connection)?;
        let media_changed = self.advance_media(elapsed, connection, outcome)?;
        // Media events execute author script too. Admit their fetch/worker/media
        // commands before publishing the report, which only retains diagnostics.
        self.admit_user_input_outcome(outcome, connection)?;
        Ok(media_changed)
    }

    fn clock_update(
        &mut self,
        outcome: ScriptOutcome,
        load: PageLoadReport,
        next_timer_micros: Option<u64>,
    ) -> AdvanceResult {
        AdvanceResult::Runtime(Box::new(RendererRuntimeUpdate {
            document: self.id,
            clock_advanced: true,
            runtime: runtime_report(
                outcome,
                self.script_runtime.is_some(),
                self.media_runtime_report(),
            ),
            load,
            next_timer_micros,
        }))
    }
}
