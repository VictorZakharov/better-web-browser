//! Installs one validated renderer presentation into its tab.

use super::*;
use crate::windows_app::accessibility::AppliedAccessibilityUpdate;
use better_web_browser::engine::LayoutOutput;

/// What one presentation changed on screen, compared with the page it replaces.
struct PresentationChanges {
    first: bool,
    damage: DisplayListDamage,
    layout: bool,
    controls: bool,
    images: bool,
    /// The glyph epoch, the glyph set or an existing glyph's pixels changed.
    glyphs: bool,
}

impl PresentationChanges {
    fn visual(&self) -> bool {
        self.first || self.layout || self.images || self.glyphs
    }

    fn full_repaint(&self) -> bool {
        self.damage.full_repaint || self.images || self.glyphs
    }
}

impl BrowserState {
    fn accepts_presentation(&self, presentation: &RendererPresentation) -> bool {
        self.navigation.owns_document(presentation.document)
            && presentation.revision > self.renderer_revision
    }

    pub(in crate::windows_app) unsafe fn activate_renderer_presentation(
        &mut self,
        mut presentation: RendererPresentation,
    ) {
        if !self.accepts_presentation(&presentation) {
            return;
        }
        let first_presentation = self.renderer_revision == 0;
        let received = Instant::now();
        if first_presentation {
            // History actions emitted by parser scripts belong to the new document.
            // The shell may still hold the outgoing document's scroll offset here.
            self.scroll_y = 0;
            self.send_accessibility_policy();
        }
        let presentation_install_started = Instant::now();
        let mut installation_timing = benchmark::InstallationTiming::start(
            self.benchmark
                .as_ref()
                .is_some_and(|b| b.native_paint.is_some()),
        );
        self.renderer_revision = presentation.revision;
        self.record_renderer_presentation_incident(&presentation, first_presentation);

        self.apply_same_document_history_updates(
            presentation.document,
            &presentation.runtime.history_actions,
        );
        if self.follow_runtime_navigation(
            &presentation.runtime,
            Some((presentation.document, presentation.revision)),
        ) {
            return;
        }

        let Some(accessibility_update) = self.apply_presented_accessibility(&presentation) else {
            return;
        };
        installation_timing.checkpoint(benchmark::InstallationStage::Accessibility);
        let next_layout = std::mem::take(&mut presentation.layout).into_layout();
        let mut changes = self.install_presented_layout(next_layout, first_presentation);
        self.sync_retained_control_rects();
        installation_timing.checkpoint(benchmark::InstallationStage::DisplayList);
        self.page_diagnostics = std::mem::take(&mut presentation.page_diagnostics);
        changes.images = self.install_image_resources(&mut presentation, first_presentation);
        installation_timing.checkpoint(benchmark::InstallationStage::Images);
        let (epoch_changed, glyphs_changed, glyphs_redefined) =
            self.install_glyph_resources(&mut presentation, first_presentation);
        changes.glyphs = epoch_changed || glyphs_changed || glyphs_redefined;
        if changes.layout {
            self.page_motion_changed();
        }
        installation_timing.checkpoint(benchmark::InstallationStage::Glyphs);
        self.commit_presentation(&presentation, &changes);
        self.apply_presentation_effects(&presentation, &changes, received);
        self.show_presentation_status(&presentation);

        installation_timing.checkpoint(benchmark::InstallationStage::Metadata);
        if presentation.runtime.runtime_active {
            self.enable_gpu_canvas_policy();
        }
        if changes.visual() {
            self.request_gpu_composition();
        }
        self.paint_installed_presentation(
            &accessibility_update,
            changes.damage,
            changes.visual(),
            changes.full_repaint(),
            first_presentation,
        );
        installation_timing.checkpoint(benchmark::InstallationStage::Painting);
        let presentation_install_time = presentation_install_started.elapsed();
        self.paint_benchmark_wheel_presentation(
            presentation.document,
            presentation.revision,
            changes.layout,
        );
        self.record_presentation_install_incident(first_presentation, presentation_install_time);
        if let Some(benchmark) = self.benchmark.as_mut() {
            benchmark.presentation_install_time += presentation_install_time;
        }
        let benchmark_completed = self.record_renderer_presentation_metrics(
            &presentation,
            changes.damage,
            first_presentation,
        );
        installation_timing.checkpoint(benchmark::InstallationStage::Metrics);
        self.record_benchmark_installation(installation_timing);
        self.continue_after_presentation(presentation, first_presentation, benchmark_completed);
    }

    unsafe fn apply_presented_accessibility(
        &mut self,
        presentation: &RendererPresentation,
    ) -> Option<AppliedAccessibilityUpdate> {
        match self.accessibility_document.apply(
            presentation.document,
            presentation.revision,
            presentation.accessibility.clone(),
        ) {
            Ok(update) => Some(update),
            Err(error) => {
                self.contain_page_engine_failure(
                    self.id,
                    format!("renderer accessibility tree was rejected: {error}"),
                );
                None
            }
        }
    }

    unsafe fn install_presented_layout(
        &mut self,
        mut next_layout: LayoutOutput,
        first: bool,
    ) -> PresentationChanges {
        next_layout.update_scroll_position(
            0.0,
            self.scroll_y.max(0) as f32 / self.page_scale().max(f32::EPSILON),
        );
        let damage = DisplayListDamage::between(&self.page_layout, &next_layout);
        let layout = !damage.is_empty();
        let controls = first
            || self.page_layout.forms != next_layout.forms
            || page_controls::native_controls_changed(&self.page_layout, &next_layout);
        if layout {
            self.page_layout = next_layout;
            let mut paint_index = std::mem::take(&mut self.paint_index);
            paint_index.rebuild(&self.page_layout.items);
            self.paint_index = paint_index;
            if !self.processing_background_tab {
                self.metrics
                    .set_retained_draw_items(self.page_layout.items.len());
            }
            self.content_height =
                (self.page_layout.content_height * self.page_scale()).ceil() as i32;
        } else {
            self.page_layout.sticky_layers = next_layout.sticky_layers;
        }
        PresentationChanges {
            first,
            damage,
            layout,
            controls,
            images: false,
            glyphs: false,
        }
    }

    unsafe fn commit_presentation(
        &mut self,
        presentation: &RendererPresentation,
        changes: &PresentationChanges,
    ) {
        self.reader_url = self
            .current_url()
            .unwrap_or(&presentation.final_url)
            .to_owned();
        self.surface = Surface::Page;
        if changes.layout {
            self.scroll_y = self.scroll_y.min(self.content_height.max(0));
        }
        self.layout_dirty = false;
        self.navigation.mark_presented(presentation.document);
        self.crashed = false;
        self.renderer_next_timer = presentation.next_timer_micros.map(Duration::from_micros);
        if changes.first {
            super::runtime::initial_presentation_clock(
                &mut self.renderer_runtime_clock,
                Instant::now(),
            );
        }
        if presentation.clock_advanced {
            self.renderer_clock_pending = false;
        }
        // Every presentation completes one renderer task. A separately in-flight clock advance
        // remains work until its clock-marked output arrives.
        self.renderer_work_pending = self.renderer_clock_pending;
        self.renderer_input_poll_budget = 0;
        if changes.first {
            self.show_committed_address(presentation);
        }
        self.update_active_tab_title(&presentation.title);
    }

    unsafe fn show_committed_address(&mut self, presentation: &RendererPresentation) {
        let committed_url = self
            .renderer_load_metrics
            .as_ref()
            .map(|metrics| metrics.final_url.as_str())
            .unwrap_or(&presentation.final_url)
            .to_owned();
        self.script_navigation.record_committed(&committed_url);
        self.omnibox_text = self.current_url().unwrap_or(&committed_url).to_owned();
        if !self.processing_background_tab {
            set_window_text(self.controls.address, &self.omnibox_text);
            set_window_text(self.controls.reader, "Reader");
        }
    }

    unsafe fn apply_presentation_effects(
        &mut self,
        presentation: &RendererPresentation,
        changes: &PresentationChanges,
        received: Instant,
    ) {
        if changes.visual() {
            // Cached scroll pixels belong to the previous immutable visual snapshot.
            // Invalidate before a wheel default action can commit its first frame.
            self.invalidate_benchmark_scroll_surface();
        }
        if presentation.runtime.viewport_scroll_y.is_some() {
            self.pending_history_scroll_y = None;
        }
        self.apply_script_viewport_scroll(presentation.runtime.viewport_scroll_y);
        self.try_restore_history_scroll();
        self.record_benchmark_wheel_decisions(
            presentation.document,
            &presentation.runtime,
            Some(presentation.revision),
            received,
        );
        self.apply_renderer_wheel_scroll(&presentation.runtime);
        if changes.layout {
            self.update_scrollbar();
        }
        if changes.controls {
            // Node IDs can be reused by the next document. Never carry an old EDIT value,
            // selection, or native-input sequence into its first presentation.
            self.recreate_page_controls(!changes.first);
        }
        if let Some(rejection) = &presentation.runtime.native_text_rejection {
            self.apply_native_text_rejection(presentation.document, rejection);
        }
    }

    unsafe fn show_presentation_status(&mut self, presentation: &RendererPresentation) {
        if presentation.runtime.navigation_url.is_some() {
            return;
        }
        let error_count = presentation.runtime.errors.len();
        let script_status = if presentation.runtime.scripts_executed == 0 && error_count == 0 {
            String::new()
        } else {
            format!(
                "  •  JS {} / {} mutations / {error_count} errors",
                presentation.runtime.scripts_executed, presentation.runtime.dom_mutations
            )
        };
        self.set_status(&format!(
            "HTTP {}  •  isolated renderer{script_status}",
            presentation.status
        ));
    }

    /// Releases the renderer for its next task, then lets queued work use the new page.
    unsafe fn continue_after_presentation(
        &mut self,
        presentation: RendererPresentation,
        first_presentation: bool,
        benchmark_completed: bool,
    ) {
        self.acknowledge_renderer_presentation(
            presentation.document,
            presentation.revision,
            true,
            true,
        );
        // Retain the just-completed popstate task's console/metrics before admitting the next
        // queued traversal, which might replace this renderer with a different document.
        if self.apply_queued_history_traversals(
            presentation.document,
            &presentation.runtime.history_actions,
        ) || self.acknowledge_history_traversal(
            presentation.document,
            presentation.runtime.history_traversal_ack,
        ) {
            return;
        }
        self.schedule_script_runtime_wakeup();
        if (first_presentation && !self.schedule_benchmark_navigation())
            || self.early_scroll_awaits_content()
        {
            self.schedule_benchmark_finish();
        }
        if benchmark_completed {
            self.finish_benchmark_after_completion();
        }
        self.document = Some(presentation.reader);
    }
}
