//! Assembly of the document snapshot that the browser paints.
use super::*;

impl DocumentRuntime {
    pub(super) fn presentation(
        &mut self,
        mut outcome: ScriptOutcome,
        style: StyleRefreshStats,
        load: PageLoadReport,
        connection: &mut ChildConnection,
        wheel: Option<WheelAcknowledgement>,
    ) -> Result<AdvanceResult, String> {
        if self.rendering_is_blocked() {
            return Ok(self.blocked_render_update(outcome, load, wheel));
        }
        self.deliver_geometry_observers(&mut outcome, connection)?;
        self.presentation_after_observers(outcome, style, load, wheel)
    }

    pub(super) fn presentation_after_observers(
        &mut self,
        mut outcome: ScriptOutcome,
        style: StyleRefreshStats,
        load: PageLoadReport,
        wheel: Option<WheelAcknowledgement>,
    ) -> Result<AdvanceResult, String> {
        // The browser can scroll its committed snapshot before this realm finishes
        // a later wheel task only when no nested scrollport can own that wheel.
        outcome.wheel_has_nested_scroll =
            Some(self.rendering_is_blocked() || self.has_wheel_reachable_nested_scroll());
        if self.script_runtime.is_none() {
            outcome.wheel_has_blocking_listeners = Some(false);
        }
        if let Some(runtime) = self.script_runtime.as_ref() {
            self.focused_node = runtime.focused_node_id();
        }
        if self.rendering_is_blocked() {
            return Ok(self.blocked_render_update(outcome, load, wheel));
        }
        self.rendering.dirty = false;
        self.rendering.frame_delayed = false;
        self.rendering.script_frame_delayed = false;
        self.rendering.frame_requested = false;
        self.rendering.last_frame = Some((
            Instant::now(),
            Duration::from_micros(load.style_micros + load.layout_micros),
        ));
        // Color-only retained presentations can refresh SVG input without
        // rebuilding geometry. Publish their current device rasters as well.
        self.page.prepare_inline_svg_images(&self.layout);
        self.page.prepare_filtered_images(&self.layout);
        self.page.title = self.page.dom.title();
        self.record_resource_totals(&mut outcome);
        let remaining = MAX_RUNTIME_REPORT_ENTRIES.saturating_sub(outcome.diagnostics.len());
        outcome
            .diagnostics
            .extend(self.page.diagnostics.drain(..).take(remaining));
        self.revision = self
            .revision
            .checked_add(1)
            .ok_or_else(|| "presentation revision exhausted".to_string())?;
        let retired_image_keys = self.retire_dynamic_images();
        let candidates = self.image_candidates();
        let glyph_epoch = self.text.borrow().glyph_epoch();
        let glyphs = self.text.borrow_mut().take_pending_glyphs();
        let page_diagnostics = diagnostics::collect(
            &self.page,
            &self.layout,
            &self.diagnostic_selectors,
            self.viewport.style_width,
            self.viewport.height,
        );
        let accessibility = self.accessibility.update(
            &self.page,
            &self.layout,
            self.viewport,
            self.focused_node,
            self.accessibility_selection,
            &self.accessibility_values,
        )?;
        let mut presentation = RendererPresentation {
            document: self.id,
            revision: self.revision,
            clock_advanced: false,
            title: self.page.title.clone(),
            final_url: self.page.source_url.clone(),
            status: self.status,
            character_set: self.page.character_set.clone(),
            reader: self.reader.clone(),
            layout: PresentedLayout::from_layout(&self.layout),
            images: Vec::new(),
            gpu_canvases: self
                .page
                .canvas_gpu_frames
                .iter()
                .map(
                    |(url, frame)| crate::renderer_protocol::PresentedGpuCanvas {
                        url: url.clone(),
                        frame: *frame,
                    },
                )
                .collect(),
            retired_image_keys,
            glyph_epoch,
            glyphs,
            // Include edge metadata before image capacity is computed from wire size.
            runtime: runtime_report_with_wheel(
                outcome,
                self.script_runtime.is_some(),
                self.media_runtime_report(),
                wheel,
            ),
            style: style_report(style),
            load,
            page_diagnostics,
            accessibility,
            // Some(0) is the largest possible timer encoding. Deferred image
            // work may change the actual timer after the wire-size preflight.
            next_timer_micros: Some(0),
        };
        self.append_bounded_images(&mut presentation, &candidates)?;
        presentation.next_timer_micros = self.next_timer_micros();
        Ok(AdvanceResult::Presentation(Box::new(presentation)))
    }

    fn record_resource_totals(&self, outcome: &mut ScriptOutcome) {
        if self.diagnostic_selectors.is_empty()
            || outcome.diagnostics.len() >= MAX_RUNTIME_REPORT_ENTRIES
        {
            return;
        }
        let decoded_image_bytes = self.page.images.values().fold(0_usize, |total, image| {
            total.saturating_add(image.bgra.len())
        });
        outcome.diagnostics.push(format!(
                "page resources: {} discovered, {} settled, {} stylesheets, {} decoded images / {} bytes, {} fonts, {} bytes remaining",
                self.page.resources.len(),
                self.loaded_resources.len(),
                self.page.external_stylesheets.len(),
                self.page.images.len(),
                decoded_image_bytes,
                self.page.fonts.len(),
                self.resource_budget
            ));
    }

    /// Forgets sent images of canvases, videos and frames that are gone, and returns their keys.
    fn retire_dynamic_images(&mut self) -> Vec<String> {
        let mut retired_image_keys = Vec::new();
        let mut active_dynamic_keys = self
            .page
            .images
            .keys()
            .filter(|key| Page::is_dynamic_image_key(key))
            .cloned()
            .collect();
        frames_paint::dynamic_image_keys(&self.frame_paint, &mut active_dynamic_keys);
        self.sent_images.retain(|key| {
            let retired = Page::is_dynamic_image_key(key) && !active_dynamic_keys.contains(key);
            if retired {
                retired_image_keys.push(key.clone());
            }
            !retired
        });
        retired_image_keys
    }

    /// Images that the browser lacks or holds in an older version, in the order to send them.
    fn image_candidates(&self) -> Vec<image_deltas::ImageDelta> {
        let mut seen_candidates = HashSet::new();
        let mut candidates = Vec::new();
        for (url, image) in &self.page.images {
            let image_update = self.page.has_image_update(url);
            let already_sent = self.sent_images.contains(url);
            if url.len() <= MAX_URL_BYTES
                && (!already_sent || image_update)
                && !self.withheld_images.contains(url)
                && seen_candidates.insert(url.clone())
            {
                candidates.push(image_deltas::ImageDelta {
                    presented: PresentedImage {
                        url: url.clone(),
                        image: image.clone(),
                    },
                    image_update,
                    frame: None,
                    already_sent,
                });
            }
        }
        frames_paint::append_image_candidates(
            &self.frame_paint,
            &self.sent_images,
            &mut seen_candidates,
            &mut candidates,
        );
        image_deltas::order_for_delivery(&mut candidates, self.last_served_image_key.as_deref());
        candidates
    }
}
