//! Benchmark completion, measurement aggregation, and artifact serialization.
use super::*;

mod evidence;
use evidence::{RendererEvidence, average_cpu_percent, json_array, milliseconds, navigation_time};

impl BrowserState {
    pub(in crate::windows_app) unsafe fn finish_benchmark(&mut self) {
        if self.benchmark_must_wait() {
            initialization::post_benchmark_finish(self.window, RENDERER_WAIT_POLL_INTERVAL);
            return;
        }

        self.flush_benchmark_filmstrip();
        self.restore_initial_scroll();
        let scroll_sample_count = self
            .benchmark
            .as_ref()
            .map(|benchmark| benchmark.scroll_samples)
            .unwrap_or(0);
        let scroll_paint = match self.measure_scroll_paints(scroll_sample_count) {
            Ok(metrics) => metrics,
            Err(error) => {
                self.set_status(&format!("Failed to measure scrolling: {error}"));
                ScrollPaintMetrics::default()
            }
        };
        if let Some(surface) = self
            .benchmark
            .as_mut()
            .and_then(|benchmark| benchmark.scroll_surface.take())
        {
            drop(surface);
        }
        let Some(benchmark) = self.benchmark.as_ref() else {
            return;
        };
        let json = self.benchmark_report(benchmark, &scroll_paint);
        let screenshot = benchmark.screenshot.clone();
        let write_result = benchmark
            .output
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(std::fs::create_dir_all)
            .transpose()
            .and_then(|_| std::fs::write(&benchmark.output, json));
        if let Err(error) = write_result {
            self.set_status(&format!("Failed to write benchmark: {error}"));
        }
        if let Some(path) = screenshot
            && let Err(error) = self.capture_screenshot(&path)
        {
            self.set_status(&format!("Failed to capture benchmark: {error}"));
        }
        DestroyWindow(self.window);
    }

    /// Whether the navigation or the renderer launch still has something to add.
    unsafe fn benchmark_must_wait(&mut self) -> bool {
        if self.benchmark.as_ref().is_some_and(|run| {
            run.error.is_none()
                && (run.navigation_scheduled
                    || !run.navigation_targets.is_empty()
                    || self.navigation.is_loading())
        }) {
            return true;
        }
        // AppContainer profile creation can outlive a short page-settle period on
        // cold hosts. Keep the window responsive while ensuring process metrics
        // include a renderer launch that is still resolving.
        self.finish_renderer_launch(self.tabs.active_id());
        if self.renderer_launch_receiver.is_none() {
            return false;
        }
        let now = Instant::now();
        self.benchmark.as_mut().is_some_and(|benchmark| {
            let deadline = benchmark
                .renderer_wait_deadline
                .get_or_insert(now + RENDERER_WAIT_TIMEOUT);
            now < *deadline
        })
    }

    unsafe fn restore_initial_scroll(&mut self) {
        let initial_scroll_y = self
            .benchmark
            .as_ref()
            .and_then(|benchmark| benchmark.early_scroll.as_ref())
            .and_then(EarlyScrollTrace::initial_scroll_y);
        if let Some(initial_scroll_y) = initial_scroll_y {
            let maximum_scroll = (self.content_height - self.viewport_height()).max(0);
            self.scroll_y = initial_scroll_y.clamp(0, maximum_scroll);
            self.compose_viewport_sticky_layers();
        }
    }

    unsafe fn benchmark_report(
        &self,
        benchmark: &BenchmarkRun,
        scroll_paint: &ScrollPaintMetrics,
    ) -> String {
        let mut client: Rect = std::mem::zeroed();
        GetClientRect(self.window, &mut client);
        let viewport_width = client.right.max(1) as f32 / self.page_scale();
        let viewport_height = self.viewport_height().max(1) as f32 / self.page_scale();
        let diagnostics = self.page_diagnostics.to_json();
        let memory = process_memory();
        let renderers = RendererEvidence::collect(
            &self
                .renderer_registry
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone(),
        );
        let effective_error = benchmark
            .error
            .clone()
            .or_else(|| renderers.first_failure.clone());
        let elapsed = benchmark.process_started.elapsed();
        let browser_cpu_ticks = process_cpu_ticks()
            .unwrap_or(benchmark.initial_cpu_ticks)
            .saturating_sub(benchmark.initial_cpu_ticks);
        let cpu_ticks = browser_cpu_ticks.saturating_add(renderers.cpu_ticks);
        let cpu_seconds = cpu_ticks as f64 / 10_000_000.0;
        let metrics = self.metrics.snapshot();
        let early_scroll = benchmark
            .early_scroll
            .as_ref()
            .map(EarlyScrollTrace::to_json)
            .unwrap_or_else(|| "null".into());
        format!(
            concat!(
                "{{\n",
                "  \"browser\": {},\n",
                "  \"headless\": true,\n",
                "  \"audio_output_probe\": {},\n",
                "  \"renderer_memory_budget\": {},\n",
                "  \"device_scale_factor\": {:.3},\n",
                "  \"requested_url\": {},\n",
                "  \"final_url\": {},\n",
                "  \"titles\": {},\n",
                "  \"error\": {},\n",
                "  \"http_status\": {},\n",
                "  \"viewport_width_css_px\": {:.3},\n",
                "  \"viewport_height_css_px\": {:.3},\n",
                "  \"window_ready_ms\": {:.3},\n",
                "  \"page_ready_ms\": {:.3},\n",
                "  \"navigation_ms\": {:.3},\n",
                "  \"network_ms\": {},\n",
                "  \"parse_ms\": {:.3},\n",
                "  \"html_parse_ms\": {:.3},\n",
                "  \"resource_processing_ms\": {:.3},\n",
                "  \"javascript_ms\": {:.3},\n",
                "  \"javascript_fetch_wait_ms\": {:.3},\n",
                "  \"style_refresh_ms\": {:.3},\n",
                "  \"layout_and_paint_ms\": {:.3},\n",
                "  \"layout_build_ms\": {:.3},\n",
                "  \"layout_tree_ms\": {:.3},\n",
                "  \"layout_finalize_ms\": {:.3},\n",
                "  \"layout_work\": {},\n",
                "  \"text_measure_count\": {},\n",
                "  \"text_shape_cache_hits\": {},\n",
                "  \"text_shape_cache_misses\": {},\n",
                "  \"text_shape_cache_flushes\": {},\n",
                "  \"text_shape_cache_entries\": {},\n",
                "  \"font_catalog_ms\": {:.3},\n",
                "  \"font_select_ms\": {:.3},\n",
                "  \"open_type_shape_ms\": {:.3},\n",
                "  \"glyph_raster_ms\": {:.3},\n",
                "  \"presentation_encode_ms\": {:.3},\n",
                "  \"presentation_decode_ms\": {:.3},\n",
                "  \"presentation_install_ms\": {:.3},\n",
                "  \"paint_ms\": {:.3},\n",
                "  \"native_paint_trace\": {},\n",
                "  \"gpu_composition\": {},\n",
                "  \"display_cadence\": {},\n",
                "  \"scroll_paint_samples\": {},\n",
                "  \"average_scroll_paint_ms\": {:.3},\n",
                "  \"maximum_scroll_paint_ms\": {:.3},\n",
                "  \"early_scroll_trace\": {},\n",
                "  \"wheel_input_trace\": {},\n",
                "  \"settle_ms\": {},\n",
                "  \"working_set_bytes\": {},\n",
                "  \"private_bytes\": {},\n",
                "  \"peak_working_set_bytes\": {},\n",
                "  \"browser_working_set_bytes\": {},\n",
                "  \"renderer_working_set_bytes\": {},\n",
                "  \"renderer_private_bytes\": {},\n",
                "  \"renderer_peak_working_set_bytes\": {},\n",
                "  \"renderer_cpu_time_ms\": {:.3},\n",
                "  \"cpu_time_ms\": {:.3},\n",
                "  \"average_cpu_percent\": {:.3},\n",
                "  \"process_count\": {},\n",
                "  \"downloaded_bytes\": {},\n",
                "  \"javascript_scripts_executed\": {},\n",
                "  \"javascript_scripts_executed_at_page_ready\": {},\n",
                "  \"javascript_dom_mutations\": {},\n",
                "  \"render_checkpoints\": {},\n",
                "  \"render_mutations_coalesced\": {},\n",
                "  \"invalidated_dom_nodes\": {},\n",
                "  \"style_nodes_recomputed\": {},\n",
                "  \"style_nodes_full_rebuild_equivalent\": {},\n",
                "  \"full_style_rebuilds\": {},\n",
                "  \"invalidation_fallbacks\": {},\n",
                "  \"full_layout_rebuilds\": {},\n",
                "  \"display_items_invalidated\": {},\n",
                "  \"full_paint_repaints\": {},\n",
                "  \"renderer_launch_errors\": {},\n",
                "  \"renderer_diagnostics\": {},\n",
                "  \"renderer_memory_observations\": {},\n",
                "  \"renderer_exits\": {},\n",
                "  \"javascript_errors\": {},\n",
                "  \"javascript_console\": {},\n",
                "  \"javascript_diagnostics\": {},\n",
                "  \"media\": {},\n",
                "  \"video_paint_cadence\": {},\n",
                "  \"javascript_runtime_stopped\": {},\n",
                "  \"renderer_runtime_timeline\": {},\n",
                "  \"fetch_timeline\": {},\n",
                "  \"diagnostics\": {},\n",
                "  \"retained_draw_items\": {}\n",
                "}}\n"
            ),
            json_string(BENCHMARK_ID),
            benchmark.audio_output_probe,
            json_string(self.app.active_memory_budget.setting()),
            self.page_scale(),
            json_string(&benchmark.requested_url),
            json_string(&benchmark.final_url),
            benchmark.titles.json(&self.title),
            effective_error
                .as_deref()
                .map(json_string)
                .unwrap_or_else(|| "null".into()),
            benchmark.status,
            viewport_width,
            viewport_height,
            milliseconds(benchmark.window_ready),
            milliseconds(benchmark.page_ready),
            milliseconds(navigation_time(benchmark)),
            if self.navigation.network_pending() {
                "null".into()
            } else {
                format!("{:.3}", milliseconds(benchmark.network_time))
            },
            milliseconds(benchmark.parse_time),
            milliseconds(benchmark.html_parse_time),
            milliseconds(benchmark.resource_processing_time),
            milliseconds(benchmark.script_time),
            milliseconds(benchmark.script_fetch_time),
            milliseconds(benchmark.style_refresh_time),
            milliseconds(benchmark.layout_time),
            milliseconds(benchmark.layout_build_time),
            milliseconds(benchmark.layout_tree_time),
            milliseconds(benchmark.layout_finalize_time),
            runtime_timeline::layout_work_json(benchmark.layout_work),
            benchmark.text_measure_count,
            benchmark.text_shape_cache_hits,
            benchmark.text_shape_cache_misses,
            benchmark.text_shape_cache_flushes,
            benchmark.text_shape_cache_entries,
            milliseconds(benchmark.font_catalog_time),
            milliseconds(benchmark.font_select_time),
            milliseconds(benchmark.open_type_shape_time),
            milliseconds(benchmark.glyph_raster_time),
            milliseconds(benchmark.presentation_encode_time),
            milliseconds(benchmark.presentation_decode_time),
            milliseconds(benchmark.presentation_install_time),
            milliseconds(benchmark.paint_time),
            benchmark
                .native_paint
                .as_ref()
                .map_or_else(|| "null".into(), native_paint::NativePaintTrace::to_json,),
            self.gpu_composition_report_json(),
            self.display_timing.report_json(),
            scroll_paint.samples,
            milliseconds(scroll_paint.average),
            milliseconds(scroll_paint.maximum),
            early_scroll,
            benchmark.wheel_trace.to_json(),
            benchmark.settle.as_millis(),
            memory.working_set.saturating_add(renderers.working_set),
            memory
                .private_usage
                .saturating_add(renderers.private_memory),
            memory
                .peak_working_set
                .saturating_add(renderers.peak_working_set),
            memory.working_set,
            renderers.working_set,
            renderers.private_memory,
            renderers.peak_working_set,
            renderers.cpu_ticks as f64 / 10_000.0,
            cpu_seconds * 1_000.0,
            average_cpu_percent(cpu_seconds, elapsed),
            1 + renderers.running,
            metrics.bytes_downloaded,
            benchmark.script_executed,
            benchmark.script_executed_at_page_ready,
            benchmark.script_mutations,
            benchmark.render_checkpoints,
            benchmark.render_mutations,
            benchmark.invalidated_nodes,
            benchmark.style_nodes_recomputed,
            benchmark.style_nodes_full_rebuild,
            benchmark.full_style_rebuilds,
            runtime_timeline::invalidation_fallbacks_json(benchmark.invalidation_fallbacks),
            benchmark.full_layout_rebuilds,
            benchmark.display_items_invalidated,
            benchmark.full_paint_repaints,
            renderers.launch_errors,
            renderers.diagnostics,
            renderers.memory_observations,
            renderers.exits,
            json_array(benchmark.script_errors.iter().map(|error| error.as_ref())),
            json_array(
                benchmark
                    .script_console
                    .iter()
                    .map(|message| message.as_ref())
            ),
            json_array(
                benchmark
                    .script_diagnostics
                    .iter()
                    .map(|message| message.as_ref())
            ),
            diagnostics::media_runtime_json(benchmark.media.as_ref()),
            benchmark.video_cadence.json(),
            benchmark.script_runtime_stopped,
            benchmark.runtime_timeline.to_json(),
            benchmark
                .fetch_timeline
                .to_json(benchmark.navigation_started),
            diagnostics,
            metrics.retained_draw_items,
        )
    }
}
