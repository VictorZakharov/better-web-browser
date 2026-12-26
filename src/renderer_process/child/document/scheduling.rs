//! Nonblocking work selection and rendering checkpoints for a retained document.
use super::*;

mod deadline;
mod diagnostics;
use deadline::wake_micros;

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
        if self.has_pending_geometry_observers()
            || (self.pending_viewport_scroll_event && !self.rendering_is_blocked())
            || (self.resource_render_pending && !self.rendering.frame_delayed)
            || self.resource_event_pending
            || (self.rendering.dirty
                && !self.rendering_is_blocked()
                && !self.rendering.frame_delayed)
        {
            return Some(0);
        }
        let runtime_timer = self
            .script_runtime
            .as_mut()
            .and_then(ScriptRuntime::next_timer_delay)
            .map(wake_micros);
        let runtime_timer = if self.has_post_load_work() {
            Some(runtime_timer.unwrap_or(0).min(10_000))
        } else {
            runtime_timer
        };
        [
            runtime_timer,
            self.media_timer_micros(),
            self.peer_video_timer_micros(),
            (self.pending_graph_audio_chunk.is_some()
                || self.pending_graph_audio_start.is_some()
                || self.pending_graph_audio_close.is_some())
            .then_some(10_000),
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
            return Ok(AdvanceResult::Runtime(Box::new(RendererRuntimeUpdate {
                document: self.id,
                clock_advanced: true,
                runtime: runtime_report(
                    ScriptOutcome::default(),
                    self.script_runtime.is_some(),
                    self.media_runtime_report(),
                ),
                load: PageLoadReport::default(),
                next_timer_micros: None,
            })));
        }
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
        let mut resources_changed = std::mem::take(&mut self.resource_render_pending);
        let mut resource_style_changed = std::mem::take(&mut self.resource_style_refresh_pending);
        let mut non_style_resources_changed =
            std::mem::take(&mut self.resource_non_style_render_pending);
        if let Some(changes) = self.finish_ready_resource_preloads(connection)? {
            resources_changed |= changes.render;
            resource_style_changed |= changes.style;
            non_style_resources_changed |= changes.non_style;
        }
        merge_outcome(
            &mut outcome,
            std::mem::take(&mut self.pending_async_outcome),
            self.page.dom.document.id(),
        );
        if resources_changed {
            self.text.borrow_mut().register_web_fonts(&self.page.fonts);
            self.sync_script_layout_page();
        }
        let mut script_time = Duration::ZERO;
        let async_script_started = Instant::now();
        connection.report_renderer_task_stage(format!(
            "checking deferred scripts for {}",
            self.page.source_url
        ))?;
        self.advance_parser(connection, &mut outcome)?;
        if self.encoding_restart_pending() {
            connection.send_state_mutations(self.id, self.last_input_sequence, &mut outcome)?;
            return Ok(AdvanceResult::EncodingRestart);
        }
        self.execute_pending_parser_script(connection, &mut outcome)?;
        script_time += async_script_started.elapsed();
        connection.send_network_state_updates(self.id, &mut outcome)?;
        self.start_pending_fetches(connection)?;
        let document_url = self.page.source_url.clone();
        let document_root = self.page.dom.document.id();
        let worker_actions = std::mem::take(&mut self.pending_worker_actions);
        connection
            .report_renderer_task_stage(format!("driving workers for {}", self.page.source_url))?;
        self.workers.drive(
            worker_actions,
            workers::WorkerDriveContext {
                connection,
                document: self.id,
                document_url: &document_url,
                runtime: &mut self.script_runtime,
                document_root,
                outcome: &mut outcome,
            },
        )?;

        connection.send_network_state_updates(self.id, &mut outcome)?;
        self.start_dynamic_script_fetches(connection)?;
        self.finish_ready_dynamic_scripts(connection)?;

        // Earlier script/resource callbacks may have introduced new load-delaying resources.
        // Discover them at this checkpoint before permitting the later window-load task.
        self.publish_document_load_readiness(resources_changed || outcome.render_requested);
        let scroll_event =
            !self.rendering_is_blocked() && std::mem::take(&mut self.pending_viewport_scroll_event);
        if scroll_event {
            let (x, y) = self.page.dom.document.scroll_offset.get();
            let result =
                self.dispatch_user_input(crate::engine::UserInputEvent::Scroll { x, y })?;
            merge_outcome(&mut outcome, result.outcome, self.page.dom.document.id());
        }
        if let Some(runtime) = self.script_runtime.as_mut() {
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
                    let _ = connection
                        .report_renderer_task_stage(format!("{stage} for {document_url}"));
                };
                runtime.advance_time_with_loader_and_stage_reporter(
                    elapsed,
                    callback_limit,
                    None,
                    Some(&mut reporter),
                )
            };
            script_time += timer_started.elapsed();
            merge_outcome(&mut outcome, timed, self.page.dom.document.id());
        }
        connection.send_network_state_updates(self.id, &mut outcome)?;
        self.pending_fetches.append(&mut outcome.fetch_actions);
        self.pending_websockets
            .append(&mut outcome.websocket_actions);
        self.pending_databases.append(&mut outcome.database_actions);
        self.pending_speech_requests
            .append(&mut outcome.speech_actions);
        self.pending_notification_requests
            .append(&mut outcome.notification_actions);
        self.pending_protocol_handler_requests
            .append(&mut outcome.protocol_handler_actions);
        self.pending_permission_requests
            .append(&mut outcome.permission_actions);
        self.pending_geolocation_requests
            .append(&mut outcome.geolocation_actions);
        self.pending_media_device_requests
            .append(&mut outcome.media_device_actions);
        self.pending_sensor_requests
            .append(&mut outcome.sensor_actions);
        self.pending_clipboard_requests
            .append(&mut outcome.clipboard_actions);
        self.pending_credential_requests
            .append(&mut outcome.credential_actions);
        self.pending_device_requests
            .append(&mut outcome.device_actions);
        self.start_dynamic_script_fetches(connection)?;
        let worker_actions = std::mem::take(&mut outcome.worker_actions);
        connection.report_renderer_task_stage(format!(
            "driving post-script workers for {}",
            self.page.source_url
        ))?;
        self.workers.drive(
            worker_actions,
            workers::WorkerDriveContext {
                connection,
                document: self.id,
                document_url: &document_url,
                runtime: &mut self.script_runtime,
                document_root,
                outcome: &mut outcome,
            },
        )?;
        connection.send_policy_updates(self.id, &mut outcome)?;
        self.pending_fetches.append(&mut outcome.fetch_actions);
        self.pending_websockets
            .append(&mut outcome.websocket_actions);
        self.pending_databases.append(&mut outcome.database_actions);
        self.pending_speech_requests
            .append(&mut outcome.speech_actions);
        self.pending_notification_requests
            .append(&mut outcome.notification_actions);
        self.pending_protocol_handler_requests
            .append(&mut outcome.protocol_handler_actions);
        self.pending_permission_requests
            .append(&mut outcome.permission_actions);
        self.pending_geolocation_requests
            .append(&mut outcome.geolocation_actions);
        self.pending_media_device_requests
            .append(&mut outcome.media_device_actions);
        self.pending_sensor_requests
            .append(&mut outcome.sensor_actions);
        self.pending_clipboard_requests
            .append(&mut outcome.clipboard_actions);
        self.pending_credential_requests
            .append(&mut outcome.credential_actions);
        self.pending_device_requests
            .append(&mut outcome.device_actions);
        self.apply_media_actions(&mut outcome, connection)?;
        self.apply_graph_audio_actions(&mut outcome, connection)?;
        let media_changed = self.advance_media(elapsed, connection, &mut outcome)?;
        // Media events execute author script too. Admit their fetch/worker/media
        // commands before publishing the report, which only retains diagnostics.
        self.admit_user_input_outcome(&mut outcome, connection)?;

        if !self.rendering_is_blocked() {
            self.color_paint
                .merge_due(&mut outcome, self.page.dom.document.id(), Instant::now());
        }

        let wants_frame =
            resources_changed || outcome.render_requested || media_changed || self.rendering.dirty;
        let resources_only = resources_changed
            && !outcome.render_requested
            && !media_changed
            && !scroll_event
            && !self.has_pending_geometry_observers();
        // Nested zero-delay timers are clamped to 4 ms, so count what falls due within a frame.
        let tasks_ready = self
            .script_runtime
            .as_ref()
            .is_some_and(|runtime| runtime.has_task_due_within(Duration::from_millis(16)));
        let arrivals = super::rendering::FrameArrivals {
            resources: resources_changed,
            only: resources_only,
            tasks_ready,
        };
        if wants_frame && self.background_frame_waits(arrivals) {
            self.start_presentational_preloads(connection)?;
            let load = self.finish_load_report(PageLoadReport {
                script_micros: micros(script_time),
                ..PageLoadReport::default()
            });
            let resources = [
                resources_changed,
                resource_style_changed,
                non_style_resources_changed,
            ];
            if resources_changed && let Some(withheld) = self.paint_only_image_arrivals() {
                return self.present_arrived_images(outcome, resources, load, withheld);
            }
            return Ok(self.delay_background_frame(outcome, resources, load));
        }
        // Script execution, console output, storage/cookie traffic, and worker progress are not
        // visual invalidations. Sending a complete display-list snapshot for those tasks made
        // timer-heavy pages continuously serialize, install, and repaint an unchanged document.
        let style_started = Instant::now();
        self.page.reset_resource_diagnostic();
        let canvas_repaint = self.try_repaint_canvas_surfaces(
            &outcome,
            resources_changed,
            resource_style_changed,
            media_changed,
        );
        let mut retained_style_repaint = false;
        let style = if canvas_repaint {
            StyleRefreshStats::default()
        } else if self.can_refresh_style_without_geometry(
            &outcome,
            resources_changed,
            resource_style_changed,
            media_changed,
        ) {
            let (stats, retained) = self.refresh_style_paint(&outcome);
            retained_style_repaint = retained;
            stats
        } else if outcome.render_requested {
            let flags = [resources_changed, resource_style_changed, media_changed];
            let (stats, repainted) = self.refresh_requested_styles(connection, &outcome, flags)?;
            retained_style_repaint = repainted;
            stats
        } else if self.styles_deferred() {
            self.refresh_checkpoint_styles(None)
        } else if resource_style_changed || self.page.has_deferred_style_invalidation() {
            // An arrived stylesheet restyles the subjects of the rules it changed.
            self.refresh_checkpoint_styles(Some(&outcome.invalidation))
        } else {
            StyleRefreshStats::default()
        };
        let style_time = style_started.elapsed();
        let mut needs_present = resources_changed
            || media_changed
            || outcome.render_requested
            || (self.rendering.dirty && !self.rendering_is_blocked());
        // A rendering checkpoint can discover resources in newly-created shadow trees. Start the
        // browser fetch now, but do not wait inside this renderer task. The response path installs
        // the completed batch and presents the resulting layout without blocking heartbeats.
        self.start_presentational_preloads(connection)?;
        let layout_started = Instant::now();
        let unseen_layout_due = self.unseen_layout_is_due();
        // Reuse only box geometry. A hidden DOM change can still update the document title
        // or an accessibility name, so keep the regular presentation/metadata path.
        if (resources_changed
            && (!resource_style_changed
                || non_style_resources_changed
                || style.changed_styles != 0
                || style.removed_styles != 0
                || style.layout_changed
                || style.non_deferable_paint_changes))
            || self
                .script_runtime
                .as_ref()
                .is_some_and(ScriptRuntime::has_pending_frame_layout)
            || (self.rendering.dirty && !self.rendering_is_blocked())
            || (unseen_layout_due && !self.rendering_is_blocked())
            || (outcome.render_requested
                && !canvas_repaint
                && !retained_style_repaint
                && !self
                    .page
                    .invalidation_is_nonrendered(&outcome.invalidation, &style)
                && !self.unseen_layout_waits(&outcome, &style))
        {
            connection.report_renderer_task_stage(format!(
                "rebuilding layout for {}",
                self.page.source_url
            ))?;
            let independent_styles =
                !unseen_layout_due && self.can_reuse_fixed_layout(resources_changed, &style);
            if self.rebuild_layout_for_invalidation(
                independent_styles.then_some(&outcome.invalidation),
            ) && !self.diagnostic_selectors.is_empty()
            {
                outcome
                    .diagnostics
                    .push("Layout checkpoint refreshed independent fixed layers".into());
            }
        } else {
            self.renew_script_layout_styles();
        }
        needs_present |= self.deliver_geometry_observers(&mut outcome, connection)?;
        let layout_time = layout_started.elapsed();
        if needs_present {
            self.record_render_checkpoint(
                &mut outcome,
                &style,
                style_time,
                layout_time,
                canvas_repaint,
                retained_style_repaint,
            );
        }
        let load = self.finish_load_report(PageLoadReport {
            script_micros: micros(script_time),
            style_micros: micros(style_time),
            layout_micros: micros(layout_time),
            ..PageLoadReport::default()
        });
        if needs_present {
            self.presentation_after_observers(outcome, style, load, None)
                .map(|mut presentation| {
                    match &mut presentation {
                        AdvanceResult::Presentation(value) => value.clock_advanced = true,
                        AdvanceResult::Runtime(value) => value.clock_advanced = true,
                        AdvanceResult::EncodingRestart => {}
                    }
                    presentation
                })
        } else {
            let next_timer_micros = self.next_timer_micros();
            Ok(AdvanceResult::Runtime(Box::new(RendererRuntimeUpdate {
                document: self.id,
                clock_advanced: true,
                runtime: runtime_report(
                    outcome,
                    self.script_runtime.is_some(),
                    self.media_runtime_report(),
                ),
                load,
                next_timer_micros,
            })))
        }
    }
}
