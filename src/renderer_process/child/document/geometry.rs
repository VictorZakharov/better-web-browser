//! Shared renderer and synchronous CSSOM View layout checkpoints.

use super::*;

struct GeometryTextMeasurer<'a, M> {
    inner: &'a mut M,
    profile: bool,
    elapsed: Duration,
}

#[cfg(test)]
mod tests;

// Script geometry must measure exactly as rendering does, and identify its results the same
// way: without the epoch, no forced layout reused anything, even the page's own retained layouts.
impl<M: crate::engine::TextMeasurer> crate::engine::TextMeasurer for GeometryTextMeasurer<'_, M> {
    fn normal_line_height(&mut self, font: &crate::engine::FontSpec) -> f32 {
        self.inner.normal_line_height(font)
    }
    fn layout_cache_epoch(&self) -> Option<u64> {
        self.inner.layout_cache_epoch()
    }
    fn text_geometry(
        &mut self,
        text: &str,
        font: &crate::engine::FontSpec,
    ) -> crate::engine::layout::TextGeometry {
        let started = self.profile.then(std::time::Instant::now);
        let result = self.inner.text_geometry(text, font);
        if let Some(started) = started {
            self.elapsed += started.elapsed();
        }
        result
    }
    fn measure(&mut self, text: &str, font: &crate::engine::FontSpec) -> (f32, f32) {
        let started = self.profile.then(std::time::Instant::now);
        let result = self.inner.measure(text, font);
        if let Some(started) = started {
            self.elapsed += started.elapsed();
        }
        result
    }
}

impl DocumentRuntime {
    pub(super) fn has_pending_geometry_observers(&self) -> bool {
        if self.rendering_is_blocked() {
            return false;
        }
        self.geometry_observers_pending
            || self.resize_observers_pending
            || self
                .script_runtime
                .as_ref()
                .is_some_and(ScriptRuntime::has_pending_resize_observers)
            || self.script_runtime.as_ref().is_some_and(|runtime| {
                runtime.has_pending_intersection_observers() || runtime.has_intersection_task()
            })
    }

    /// Settle observer mutations before presenting. The runtime performs the depth-bounded
    /// style/layout loop; only its final state needs a paintable display list.
    pub(super) fn deliver_geometry_observers(
        &mut self,
        outcome: &mut ScriptOutcome,
        connection: &mut ChildConnection,
    ) -> Result<bool, String> {
        let changed = self.deliver_resize_observers(outcome, connection)?;
        self.sample_intersection_observers(outcome);
        Ok(changed)
    }

    pub(super) fn sample_intersection_observers(&mut self, outcome: &mut ScriptOutcome) {
        if self.rendering_is_blocked() {
            return;
        }
        let requested = std::mem::take(&mut self.geometry_observers_pending);
        if let Some(runtime) = self.script_runtime.as_mut()
            && (requested || runtime.has_pending_intersection_observers())
        {
            merge_outcome(
                outcome,
                runtime.gather_intersection_observers(),
                self.page.dom.document.id(),
            );
        }
    }

    fn deliver_resize_observers(
        &mut self,
        outcome: &mut ScriptOutcome,
        connection: &mut ChildConnection,
    ) -> Result<bool, String> {
        if self.rendering_is_blocked() {
            return Ok(false);
        }
        if !self.resize_observers_pending
            && !self
                .script_runtime
                .as_ref()
                .is_some_and(ScriptRuntime::has_pending_resize_observers)
        {
            return Ok(false);
        }
        self.resize_observers_pending = false;
        let Some(runtime) = self.script_runtime.as_mut() else {
            return Ok(false);
        };
        let mut observed = runtime.notify_resize_observers();
        self.admit_user_input_outcome(&mut observed, connection)?;
        let changed = observed.render_requested;
        if changed {
            self.page.refresh_resources_after_invalidation_for_viewport(
                self.viewport.style_width,
                self.viewport.height,
                &observed.invalidation,
            );
            self.start_presentational_preloads(connection)?;
            self.rebuild_layout();
            // Repainting the layout already settled by the loop does not start another loop.
            self.resize_observers_pending = false;
        }
        merge_outcome(outcome, observed, self.page.dom.document.id());
        Ok(changed)
    }

    pub(super) fn sync_script_layout_page(&mut self) {
        self.guess_viewport_overflow();
        self.script_layout_viewport.set(self.viewport);
        let mut snapshot = self.script_layout_page.borrow_mut();
        snapshot.synchronize_layout_snapshot(&self.page);
        // The CSSOM flush callback below builds missing styles on demand. Publishing already
        // computed geometry must not eagerly build a second style tree that script may never read.
        let seeded = snapshot.awaits_style_seed();
        drop(snapshot);
        if seeded && let Some(runtime) = self.script_runtime.as_mut() {
            runtime.discard_layout_invalidation();
        }
    }

    /// Keeps the snapshot's starting styles current when a checkpoint restyled the page without
    /// a layout to publish. The next geometry read would otherwise style the whole document.
    pub(super) fn renew_script_layout_styles(&mut self) {
        let renewed = self
            .script_layout_page
            .borrow_mut()
            .renew_style_seed(&self.page);
        if renewed && let Some(runtime) = self.script_runtime.as_mut() {
            runtime.discard_layout_invalidation();
        }
    }

    pub(super) fn script_layout_flush_callback(
        &self,
    ) -> crate::engine::script::LayoutFlushCallback {
        let page = Rc::clone(&self.script_layout_page);
        let viewport = Rc::clone(&self.script_layout_viewport);
        let text = Rc::clone(&self.text);
        let mut geometry_ready = false;
        Box::new(move |invalidation, metrics| {
            let started = std::time::Instant::now();
            let viewport = viewport.get();
            let mut page = page.borrow_mut();
            page.wanted_contents
                .borrow_mut()
                .boxes
                .extend(metrics.wanted_contents);
            let detached = (geometry_ready && metrics.retained.is_some())
                .then(|| {
                    crate::engine::layout::engine::detached_box::DetachedBox::changed_by(
                        &page,
                        [viewport.width, viewport.height, viewport.style_width],
                        invalidation,
                    )
                })
                .flatten();
            let style_refresh = page.refresh_layout_styles_after_invalidation_for_viewport(
                viewport.style_width,
                viewport.height,
                invalidation,
            );
            metrics.style = started.elapsed();
            metrics.rebuilt_rules = style_refresh.full_rebuild;
            metrics.elements = style_refresh.element_style_time;
            metrics.pseudos = style_refresh.pseudo_style_time;
            metrics.layout_style_changed = style_refresh.layout_changed;
            // Attribute invalidation is conservative because arbitrary attributes can participate
            // in selectors. Recompute styles first, then retain the current geometry when neither
            // computed box styles nor content/intrinsic sizing changed. This is the same
            // style-before-layout gate used by mature rendering engines and prevents repeated
            // ARIA/data updates from forcing full synchronous page layouts.
            if geometry_ready
                && !metrics.hit_test_requested
                && metrics.wanted_contents.is_none()
                && !metrics.scroll_changed
                && !style_refresh.layout_changed
                && !invalidation.impact.affects_intrinsic_size()
            {
                return None;
            }
            let mut text = text.borrow_mut();
            let started = std::time::Instant::now();
            let mut geometry_text = GeometryTextMeasurer {
                inner: &mut *text,
                profile: metrics.profile,
                elapsed: Duration::ZERO,
            };
            if !style_refresh.full_rebuild
                && let Some(detached) = detached
                && let Some(retained) = metrics.retained.as_mut()
                && detached.measure(&page, retained, &mut geometry_text)
            {
                metrics.text_measure = geometry_text.elapsed;
                metrics.layout = started.elapsed();
                return None;
            }
            let geometry = if metrics.hit_test_requested {
                crate::engine::layout_page_with_style_viewport(
                    &page,
                    viewport.width,
                    viewport.height,
                    viewport.style_width,
                    &mut geometry_text,
                )
            } else {
                crate::engine::layout_geometry_with_style_viewport(
                    &page,
                    viewport.width,
                    viewport.height,
                    viewport.style_width,
                    &mut geometry_text,
                )
            };
            metrics.text_measure = geometry_text.elapsed;
            metrics.layout = started.elapsed();
            metrics.content_height = Some(geometry.content_height);
            if metrics.hit_test_requested {
                metrics.hit_test_snapshot =
                    Some(crate::engine::layout::HitTestSnapshot::from_layout(
                        &geometry,
                        &page.dom.document,
                    ));
            }
            metrics.omitted_contents = geometry.omitted_contents;
            metrics.resize_boxes = Some(geometry.resize_boxes);
            metrics.fragments = Some(geometry.fragments);
            metrics.scroll_boxes = Some(geometry.scroll_boxes);
            metrics.sticky_offsets = Some(geometry.sticky_offsets);
            geometry_ready = true;
            Some(geometry.node_bounds)
        })
    }

    /// Nested documents lay out on demand with the same text system as composed frame paint.
    pub(super) fn script_frame_layout_service(&self) -> crate::engine::script::FrameLayoutService {
        let text = Rc::clone(&self.text);
        Rc::new(move |page, width, height, hit_test| {
            // Paint composition holds the text system while it lays frames out; a geometry
            // read that reaches this during that window keeps the published geometry.
            let mut text = text.try_borrow_mut().ok()?;
            Some(if hit_test {
                crate::engine::layout_page_with_style_viewport(
                    page, width, height, width, &mut *text,
                )
            } else {
                crate::engine::layout_geometry_with_style_viewport(
                    page, width, height, width, &mut *text,
                )
            })
        })
    }

    pub(super) fn rebuild_layout(&mut self) {
        self.rebuild_layout_for_invalidation(None);
    }

    pub(super) fn can_reuse_fixed_layout(
        &self,
        resources_changed: bool,
        style: &StyleRefreshStats,
    ) -> bool {
        !resources_changed
            && !style.full_rebuild
            && !self.rendering.dirty
            && !self
                .script_runtime
                .as_ref()
                .is_some_and(ScriptRuntime::has_pending_frame_layout)
    }

    /// Whether some vertically scrollable nested scrollport could own a wheel. A wheel scrolls the
    /// nearest scrollable composed ancestor of its hit-test target, so a scrollport whose whole
    /// composed subtree is excluded from hit testing (`visibility: hidden` or
    /// `pointer-events: none` without a hit-testable descendant, such as a closed dropdown
    /// menu) can never own one and must not disable the browser's early viewport scroll.
    pub(super) fn has_wheel_reachable_nested_scroll(&self) -> bool {
        self.layout.scroll_boxes.iter().any(|(id, scroll)| {
            scroll.user_y
                && scroll.content_height > scroll.port.height
                && self.page.dom.find_node(*id).is_none_or(|node| {
                    crate::engine::dom::Node::composed_descendants(&node)
                        .any(|node| !self.layout.hit_excluded.contains(&node.id()))
                })
        })
    }

    pub(super) fn rebuild_layout_for_invalidation(
        &mut self,
        invalidation: Option<&crate::engine::invalidation::RenderInvalidation>,
    ) -> bool {
        self.sync_script_layout_page();
        // A blocked rendering opportunity does not need a paintable display list.
        // Keep the CSSOM snapshot current: explicit geometry reads still flush it
        // synchronously, independent of this deferred presentation path.
        if self.rendering_is_blocked() {
            self.rendering.dirty = true;
            return false;
        }
        self.page.prune_detached_canvas_images();
        self.install_canvas_presentation();
        let mut text = self.text.borrow_mut();
        text.reset_layout_metrics();
        let refreshed = invalidation.is_some_and(|invalidation| {
            self.layout.try_refresh_fixed_layers(
                &self.page,
                [
                    self.viewport.width,
                    self.viewport.height,
                    self.viewport.style_width,
                ],
                invalidation,
                &mut *text,
            )
        });
        if !refreshed {
            self.rendering.unseen_since = None;
            self.layout = layout_page_with_style_viewport(
                &self.page,
                self.viewport.width,
                self.viewport.height,
                self.viewport.style_width,
                &mut *text,
            );
        }
        drop(text);
        if self.withdraw_refuted_overflow_guess() {
            return self.rebuild_layout_for_invalidation(None);
        }
        self.page.prepare_css_images(&mut self.layout);
        self.page.prepare_inline_svg_images(&self.layout);
        self.page.prepare_filtered_images(&self.layout);
        self.compose_embedded_frames();
        if let Some(runtime) = self.script_runtime.as_mut() {
            runtime.finish_frame_layout_attempt();
            let mut frame_viewports = Vec::new();
            super::frames_paint::viewports(&self.frame_paint, &mut frame_viewports);
            let child_outcome = runtime.dispatch_frame_viewports(&frame_viewports);
            merge_outcome(
                &mut self.pending_async_outcome,
                child_outcome,
                self.page.dom.document.id(),
            );
        }
        self.compose_media_captions();
        // Every completed full layout paints current computed colors, including
        // pending hover colors absorbed by an unrelated resize/resource change.
        self.color_paint.clear();
        self.publish_script_geometry();
        refreshed
    }

    /// Shows script the boxes of the current layout and lets observers compare them.
    pub(super) fn publish_script_geometry(&mut self) {
        if let Some(runtime) = self.script_runtime.as_mut() {
            runtime.set_layout_geometry(&self.layout.node_bounds);
            runtime.set_omitted_contents(&self.layout.omitted_contents);
            runtime.set_hit_test_snapshot(&self.layout);
            runtime.set_layout_fragments(&self.layout.fragments);
            runtime.set_resize_boxes(&self.layout.resize_boxes);
            runtime.set_scroll_boxes(&self.layout.scroll_boxes);
            runtime.set_sticky_offsets(&self.layout.sticky_offsets);
            runtime.set_layout_content_height(self.layout.content_height);
            self.geometry_observers_pending = true;
            self.resize_observers_pending = true;
        }
    }
}
