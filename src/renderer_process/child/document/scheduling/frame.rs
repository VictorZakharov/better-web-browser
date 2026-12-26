//! The rendering checkpoint at the end of a scheduler turn.
use super::super::rendering::FrameArrivals;
use super::*;

struct FrameStyle {
    stats: StyleRefreshStats,
    time: Duration,
    canvas_repaint: bool,
    retained_repaint: bool,
}

impl DocumentRuntime {
    pub(super) fn render_turn(
        &mut self,
        mut tasks: TurnTasks,
        connection: &mut ChildConnection,
    ) -> Result<AdvanceResult, String> {
        if !self.rendering_is_blocked() {
            self.color_paint.merge_due(
                &mut tasks.outcome,
                self.page.dom.document.id(),
                Instant::now(),
            );
        }
        if self.postpones_frame(&tasks) {
            return self.postpone_frame(tasks, connection);
        }
        let style = self.refresh_frame_styles(&tasks, connection)?;
        let mut needs_present =
            tasks.changed_page() || (self.rendering.dirty && !self.rendering_is_blocked());
        // A rendering checkpoint can discover resources in newly-created shadow trees. Start the
        // browser fetch now, but do not wait inside this renderer task. The response path installs
        // the completed batch and presents the resulting layout without blocking heartbeats.
        self.start_presentational_preloads(connection)?;
        let layout_started = Instant::now();
        self.refresh_frame_layout(&mut tasks, &style, connection)?;
        needs_present |= self.deliver_geometry_observers(&mut tasks.outcome, connection)?;
        self.publish_frame(tasks, style, layout_started.elapsed(), needs_present)
    }

    fn postpones_frame(&self, tasks: &TurnTasks) -> bool {
        let resources_changed = tasks.resources.render;
        let wants_frame = tasks.changed_page() || self.rendering.dirty;
        let resources_only = resources_changed
            && !tasks.outcome.render_requested
            && !tasks.media_changed
            && !tasks.scrolled
            && !self.has_pending_geometry_observers();
        // Nested zero-delay timers are clamped to 4 ms, so count what falls due within a frame.
        let tasks_ready = self
            .script_runtime
            .as_ref()
            .is_some_and(|runtime| runtime.has_task_due_within(Duration::from_millis(16)));
        let arrivals = FrameArrivals {
            resources: resources_changed,
            only: resources_only,
            tasks_ready,
        };
        wants_frame && self.background_frame_waits(arrivals)
    }

    fn postpone_frame(
        &mut self,
        tasks: TurnTasks,
        connection: &mut ChildConnection,
    ) -> Result<AdvanceResult, String> {
        self.start_presentational_preloads(connection)?;
        let load = self.finish_load_report(PageLoadReport {
            script_micros: micros(tasks.script_time),
            ..PageLoadReport::default()
        });
        let resources = [
            tasks.resources.render,
            tasks.resources.style,
            tasks.resources.non_style,
        ];
        if tasks.resources.render
            && let Some(withheld) = self.paint_only_image_arrivals()
        {
            return self.present_arrived_images(tasks.outcome, resources, load, withheld);
        }
        Ok(self.delay_background_frame(tasks.outcome, resources, load))
    }

    // Script execution, console output, storage/cookie traffic, and worker progress are not
    // visual invalidations. Sending a complete display-list snapshot for those tasks made
    // timer-heavy pages continuously serialize, install, and repaint an unchanged document.
    fn refresh_frame_styles(
        &mut self,
        tasks: &TurnTasks,
        connection: &mut ChildConnection,
    ) -> Result<FrameStyle, String> {
        let outcome = &tasks.outcome;
        let flags @ [resources_changed, resource_style_changed, media_changed] = [
            tasks.resources.render,
            tasks.resources.style,
            tasks.media_changed,
        ];
        let started = Instant::now();
        self.page.reset_resource_diagnostic();
        let canvas_repaint = self.try_repaint_canvas_surfaces(
            outcome,
            resources_changed,
            resource_style_changed,
            media_changed,
        );
        let (stats, retained_repaint) = if canvas_repaint {
            (StyleRefreshStats::default(), false)
        } else if self.can_refresh_style_without_geometry(
            outcome,
            resources_changed,
            resource_style_changed,
            media_changed,
        ) {
            self.refresh_style_paint(outcome)
        } else if outcome.render_requested {
            self.refresh_requested_styles(connection, outcome, flags)?
        } else if self.styles_deferred() {
            (self.refresh_checkpoint_styles(None), false)
        } else if resource_style_changed || self.page.has_deferred_style_invalidation() {
            // An arrived stylesheet restyles the subjects of the rules it changed.
            let stats = self.refresh_checkpoint_styles(Some(&outcome.invalidation));
            (stats, false)
        } else {
            (StyleRefreshStats::default(), false)
        };
        Ok(FrameStyle {
            stats,
            time: started.elapsed(),
            canvas_repaint,
            retained_repaint,
        })
    }

    fn refresh_frame_layout(
        &mut self,
        tasks: &mut TurnTasks,
        style: &FrameStyle,
        connection: &mut ChildConnection,
    ) -> Result<(), String> {
        let unseen_layout_due = self.unseen_layout_is_due();
        // Reuse only box geometry. A hidden DOM change can still update the document title
        // or an accessibility name, so keep the regular presentation/metadata path.
        if !self.needs_layout(tasks, style, unseen_layout_due) {
            self.renew_script_layout_styles();
            return Ok(());
        }
        connection.report_renderer_task_stage(format!(
            "rebuilding layout for {}",
            self.page.source_url
        ))?;
        let independent_styles =
            !unseen_layout_due && self.can_reuse_fixed_layout(tasks.resources.render, &style.stats);
        if self.rebuild_layout_for_invalidation(
            independent_styles.then_some(&tasks.outcome.invalidation),
        ) && !self.diagnostic_selectors.is_empty()
        {
            tasks
                .outcome
                .diagnostics
                .push("Layout checkpoint refreshed independent fixed layers".into());
        }
        Ok(())
    }

    fn needs_layout(
        &mut self,
        tasks: &TurnTasks,
        style: &FrameStyle,
        unseen_layout_due: bool,
    ) -> bool {
        resources_need_layout(&tasks.resources, &style.stats)
            || self
                .script_runtime
                .as_ref()
                .is_some_and(ScriptRuntime::has_pending_frame_layout)
            || ((self.rendering.dirty || unseen_layout_due) && !self.rendering_is_blocked())
            || (tasks.outcome.render_requested
                && !style.canvas_repaint
                && !style.retained_repaint
                && !self
                    .page
                    .invalidation_is_nonrendered(&tasks.outcome.invalidation, &style.stats)
                && !self.unseen_layout_waits(&tasks.outcome, &style.stats))
    }

    fn publish_frame(
        &mut self,
        tasks: TurnTasks,
        style: FrameStyle,
        layout_time: Duration,
        needs_present: bool,
    ) -> Result<AdvanceResult, String> {
        let mut outcome = tasks.outcome;
        if needs_present {
            self.record_render_checkpoint(
                &mut outcome,
                &style.stats,
                style.time,
                layout_time,
                style.canvas_repaint,
                style.retained_repaint,
            );
        }
        let load = self.finish_load_report(PageLoadReport {
            script_micros: micros(tasks.script_time),
            style_micros: micros(style.time),
            layout_micros: micros(layout_time),
            ..PageLoadReport::default()
        });
        if !needs_present {
            let next_timer_micros = self.next_timer_micros();
            return Ok(self.clock_update(outcome, load, next_timer_micros));
        }
        let mut presentation =
            self.presentation_after_observers(outcome, style.stats, load, None)?;
        match &mut presentation {
            AdvanceResult::Presentation(value) => value.clock_advanced = true,
            AdvanceResult::Runtime(value) => value.clock_advanced = true,
            AdvanceResult::EncodingRestart => {}
        }
        Ok(presentation)
    }
}

fn resources_need_layout(resources: &ResourceChanges, style: &StyleRefreshStats) -> bool {
    resources.render
        && (!resources.style
            || resources.non_style
            || style.changed_styles != 0
            || style.removed_styles != 0
            || style.layout_changed
            || style.non_deferable_paint_changes)
}
