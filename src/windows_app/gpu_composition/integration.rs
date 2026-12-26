use super::*;

/// The window area below the toolbar that the page is composed into.
#[derive(Clone, Copy)]
struct ContentArea {
    top: i32,
    width: u32,
    height: u32,
}

enum FrameOutcome {
    Composed {
        awaits_canvas: bool,
    },
    /// The swap chain or a Canvas frame is not ready yet.
    Waiting,
}

impl BrowserState {
    pub(in crate::windows_app) fn gpu_content_active(&self) -> bool {
        self.gpu_compositor
            .as_ref()
            .is_some_and(|compositor| compositor.is_active(self.navigation.active_document()))
    }

    pub(in crate::windows_app) unsafe fn compose_gpu_content(&mut self) -> bool {
        let begun = Instant::now();
        if self.processing_background_tab {
            return false;
        }
        self.gpu_composition_pending = false;
        let Some(document) = self.gpu_composition_document() else {
            return false;
        };
        let mut client: Rect = std::mem::zeroed();
        GetClientRect(self.window, &mut client);
        let top = self.toolbar_height();
        let area = ContentArea {
            top,
            width: client.width().max(1) as u32,
            height: (client.height() - top - self.status_height()).max(1) as u32,
        };
        let adapter = self
            .gpu_canvases
            .first()
            .map(|canvas| (canvas.frame.adapter_low, canvas.frame.adapter_high));
        let replacement = if self.needs_new_compositor(document, adapter) {
            let Some(started) = self.gpu_devices.take(adapter) else {
                // Not the canvas's delay, so it does not count against its handoff.
                self.gpu_composition_wait_since = Some(Instant::now());
                self.gpu_composition_pending = true;
                return self.gpu_content_active();
            };
            Some(started)
        } else {
            None
        };
        let motion_due = self.page_motion_frame_due();
        match self.compose_gpu_frame(replacement, document, area, motion_due) {
            Ok(FrameOutcome::Composed { awaits_canvas }) => {
                self.gpu_composition_pending = awaits_canvas;
                self.page_motion_delivered();
                self.gpu_frames_composed = self.gpu_frames_composed.saturating_add(1);
                self.gpu_last_submit_ms = begun.elapsed().as_secs_f64() * 1000.0;
                true
            }
            Ok(FrameOutcome::Waiting) => {
                self.page_motion_waits();
                self.gpu_composition_pending = true;
                self.gpu_content_active()
            }
            Err(error) => {
                self.fall_back_from_gpu(document, error, adapter.is_some());
                false
            }
        }
    }

    /// Names the document to compose, or releases what the CPU painter does not need.
    fn gpu_composition_document(&mut self) -> Option<DocumentId> {
        let document = self.navigation.active_document();
        if document.is_none()
            || self.gpu_canvas_disabled
            || self.gpu_repair_pending
            || self.crashed
            || self.surface != Surface::Page
        {
            self.gpu_compositor = None;
            return None;
        }
        if self.gpu_canvases.is_empty() && !self.gpu_page.is_promoted() {
            // A resized canvas temporarily has no completed GPU descriptor.
            // Unbind the old visual for CPU painting, but retain its native
            // device/caches until the next frame instead of recreating D3D.
            if let Some(compositor) = self.gpu_compositor.as_mut()
                && compositor.hide().is_err()
            {
                self.gpu_compositor = None;
            }
            return None;
        }
        document
    }

    fn needs_new_compositor(&self, document: DocumentId, adapter: Option<(u32, i32)>) -> bool {
        self.gpu_compositor.as_ref().is_none_or(|compositor| {
            let device = &compositor.device;
            compositor.document != document
                || adapter
                    .is_some_and(|adapter| (device.adapter_low, device.adapter_high) != adapter)
        })
    }

    fn check_canvas_handoff(&self) -> Result<(), String> {
        if self
            .gpu_composition_wait_since
            .is_some_and(|since| since.elapsed() >= Duration::from_secs(2))
        {
            return Err("GPU Canvas handoff did not become ready within two seconds".into());
        }
        for canvas in &self.gpu_canvases {
            if self.presented_images.get(&canvas.url).is_none_or(|image| {
                (image.width, image.height) != (canvas.frame.width, canvas.frame.height)
            }) {
                return Err("GPU Canvas has no matching document image".into());
            }
        }
        Ok(())
    }

    unsafe fn compose_gpu_frame(
        &mut self,
        replacement: Option<Result<devices::Started, String>>,
        document: DocumentId,
        area: ContentArea,
        motion_due: bool,
    ) -> Result<FrameOutcome, String> {
        let ContentArea { top, width, height } = area;
        self.check_canvas_handoff()?;
        if let Some(started) = replacement {
            self.gpu_compositor = None;
            self.gpu_compositor = Some(Compositor::new(
                started?,
                self.window,
                document,
                width,
                height,
                top,
                self.app.active_memory_budget,
            )?);
        }
        self.sample_page_motion();
        let scale = self.page_scale();
        let tab = self.tabs.active();
        let compositor = self.gpu_compositor.as_mut().unwrap();
        if !compositor.queue_available(width, height)? {
            return Ok(FrameOutcome::Waiting);
        }
        compositor.resize(width, height, top)?;
        compositor
            .frames
            .update(&compositor.device, &tab.gpu_canvases)?;
        let awaits_canvas = !compositor.frames.ready(&tab.gpu_canvases);
        // A busy GPU can take long to finish a Canvas frame. Running effects go on
        // meanwhile, over the frame it finished last.
        if awaits_canvas && !(motion_due && compositor.frames.showable(&tab.gpu_canvases)) {
            return Ok(FrameOutcome::Waiting);
        }
        let composed = compositor.paint(
            &tab.page_layout,
            &tab.presented_images,
            &tab.presented_glyphs,
            scale,
            tab.scroll_y,
        )?;
        Ok(if composed {
            FrameOutcome::Composed { awaits_canvas }
        } else {
            FrameOutcome::Waiting
        })
    }

    unsafe fn fall_back_from_gpu(&mut self, document: DocumentId, error: String, canvas: bool) {
        self.gpu_compositor = None;
        if canvas {
            self.gpu_canvas_disabled = true;
            if let Some(session) = self.renderer_session.as_ref() {
                let _ = session.set_gpu_canvas_policy(document, false);
            }
            self.gpu_fallback_reason = Some(error);
        } else {
            // The CPU painter already has every bitmap this page needs.
            self.gpu_page.decline();
            self.gpu_fallback_reason = Some(error);
            InvalidateRect(self.window, null(), 0);
        }
    }

    pub(in crate::windows_app) fn gpu_composition_report_json(&self) -> String {
        serde_json::json!({"active":self.gpu_content_active(),"frames_composed":self.gpu_frames_composed,
            "motion":self.motion_schedule.report(),"last_submit_ms":self.gpu_last_submit_ms,"fallback_reason":self.gpu_fallback_reason,
            "bitmap_cache":self.gpu_compositor.as_ref().map(|compositor|compositor.images.report()),
            "coverage_cache":self.gpu_compositor.as_ref().map(|compositor|compositor.coverage.report()),
            "scope":"native GPU submission; excludes GPU completion and DWM presentation"}).to_string()
    }

    pub(in crate::windows_app) fn enable_gpu_canvas_policy(&mut self) {
        if self.processing_background_tab
            || self.surface != Surface::Page
            || self.crashed
            || self.gpu_policy_sent
            || self.gpu_canvas_disabled
            || self.gpu_repair_pending
        {
            return;
        }
        let Some(document) = self.navigation.active_document() else {
            return;
        };
        if !self
            .presented_images
            .keys()
            .any(|url| url.starts_with("breeze-internal:canvas:"))
        {
            return;
        }
        if let Some(session) = self.renderer_session.as_ref()
            && session.set_gpu_canvas_policy(document, true).is_ok()
        {
            self.gpu_policy_sent = true;
        }
    }
}
