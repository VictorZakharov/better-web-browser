use crate::engine::invalidation::RenderInvalidation;
use crate::engine::{ScriptOutcome, StyleRefreshStats};
use crate::renderer_protocol::{
    HistoryAction, MediaRuntimeReport, RuntimeReport, StyleReport, WheelAcknowledgement,
};
use std::time::Duration;
mod telemetry;

#[cfg(test)]
mod tests;

impl super::DocumentRuntime {
    /// Completes an update's load report with the text and layout work done since the last one.
    pub(super) fn finish_load_report(
        &self,
        report: crate::renderer_protocol::PageLoadReport,
    ) -> crate::renderer_protocol::PageLoadReport {
        let mut report = self.text.borrow_mut().finish_load_report(report);
        report.layout = self.page.take_layout_stats();
        report
    }
}

pub(super) fn merge_outcome(
    target: &mut ScriptOutcome,
    mut source: ScriptOutcome,
    document_root: crate::engine::dom::NodeId,
) {
    if source.render_requested && source.invalidation.is_empty() && !source.is_surface_repaint() {
        source.invalidation = RenderInvalidation::full(document_root);
    }
    target
        .invalidation
        .merge_conservatively(source.invalidation, document_root);
    target.executed = target.executed.saturating_add(source.executed);
    target.mutation_count = target.mutation_count.saturating_add(source.mutation_count);
    target.unrendered_mutation_count = target
        .unrendered_mutation_count
        .saturating_add(source.unrendered_mutation_count);
    target.errors.append(&mut source.errors);
    target.console.append(&mut source.console);
    target.diagnostics.append(&mut source.diagnostics);
    if source.wheel_has_blocking_listeners.is_some() {
        target.wheel_has_blocking_listeners = source.wheel_has_blocking_listeners;
    }
    if source.wheel_has_nested_scroll.is_some() {
        target.wheel_has_nested_scroll = source.wheel_has_nested_scroll;
    }
    if source.navigation_url.is_some() {
        target.navigation_url = source.navigation_url;
        target.navigation_options = source.navigation_options;
    }
    if source.viewport_scroll_y.is_some() {
        target.viewport_scroll_y = source.viewport_scroll_y;
        target.viewport_wheel_delta_y = source.viewport_wheel_delta_y;
    } else {
        target.viewport_wheel_delta_y =
            (target.viewport_wheel_delta_y as f64 + source.viewport_wheel_delta_y as f64)
                .clamp(-(f32::MAX as f64), f32::MAX as f64) as f32;
    }
    target.history_actions.append(&mut source.history_actions);
    target.cookie_updates.append(&mut source.cookie_updates);
    target.storage_updates.append(&mut source.storage_updates);
    target.policy_updates.append(&mut source.policy_updates);
    target
        .storage_event_receipts
        .append(&mut source.storage_event_receipts);
    target.fetch_actions.append(&mut source.fetch_actions);
    target
        .websocket_actions
        .append(&mut source.websocket_actions);
    target.database_actions.append(&mut source.database_actions);
    target.speech_actions.append(&mut source.speech_actions);
    target
        .notification_actions
        .append(&mut source.notification_actions);
    target
        .protocol_handler_actions
        .append(&mut source.protocol_handler_actions);
    target
        .permission_actions
        .append(&mut source.permission_actions);
    target
        .geolocation_actions
        .append(&mut source.geolocation_actions);
    target
        .media_device_actions
        .append(&mut source.media_device_actions);
    target.sensor_actions.append(&mut source.sensor_actions);
    target
        .clipboard_actions
        .append(&mut source.clipboard_actions);
    target
        .credential_actions
        .append(&mut source.credential_actions);
    target.device_actions.append(&mut source.device_actions);
    target
        .file_picker_actions
        .append(&mut source.file_picker_actions);
    merge_selections(&mut target.selection_actions, source.selection_actions);
    target
        .broadcast_actions
        .append(&mut source.broadcast_actions);
    target.worker_actions.append(&mut source.worker_actions);
    target
        .fullscreen_actions
        .append(&mut source.fullscreen_actions);
    target
        .wake_lock_actions
        .append(&mut source.wake_lock_actions);
    target
        .pointer_lock_actions
        .append(&mut source.pointer_lock_actions);
    target.media_actions.append(&mut source.media_actions);
    target
        .graph_audio_actions
        .append(&mut source.graph_audio_actions);
    target.font_actions.append(&mut source.font_actions);
    target.runtime_stopped |= source.runtime_stopped;
    target.merge_render_request(source.render_requested, source.render_scope);
}

/// Keeps the newest selection of each control, dropping the oldest beyond the wire limits.
fn merge_selections(
    target: &mut Vec<crate::engine::script::ScriptSelectionAction>,
    source: Vec<crate::engine::script::ScriptSelectionAction>,
) {
    for selection in source {
        if let Some(existing) = target
            .iter_mut()
            .find(|existing| existing.node == selection.node)
        {
            *existing = selection;
        } else {
            if target.len() == crate::renderer_protocol::MAX_PENDING_TEXT_SELECTIONS {
                target.remove(0);
            }
            target.push(selection);
        }
        while target
            .iter()
            .map(|action| action.value.len())
            .sum::<usize>()
            > crate::limits::MAX_RENDERER_TEXT_INPUT_BYTES
        {
            target.remove(0);
        }
    }
}

pub(super) fn runtime_report(
    outcome: ScriptOutcome,
    runtime_active: bool,
    media: Option<MediaRuntimeReport>,
) -> RuntimeReport {
    runtime_report_with_wheel(outcome, runtime_active, media, None)
}

pub(super) fn runtime_report_with_wheel(
    mut outcome: ScriptOutcome,
    runtime_active: bool,
    media: Option<MediaRuntimeReport>,
    wheel: Option<WheelAcknowledgement>,
) -> RuntimeReport {
    RuntimeReport {
        scripts_executed: outcome.executed as u64,
        dom_mutations: outcome.mutation_count as u64,
        errors: telemetry::bounded(std::mem::take(&mut outcome.errors), "errors"),
        console: telemetry::bounded(std::mem::take(&mut outcome.console), "console"),
        diagnostics: telemetry::bounded(std::mem::take(&mut outcome.diagnostics), "diagnostics"),
        navigation_url: outcome.navigation_url,
        navigation_options: outcome.navigation_options,
        viewport_scroll_y: outcome.viewport_scroll_y,
        viewport_wheel_delta_y: outcome.viewport_wheel_delta_y,
        wheel_acknowledgements: wheel.into_iter().collect(),
        wheel_has_blocking_listeners: outcome.wheel_has_blocking_listeners,
        wheel_has_nested_scroll: outcome.wheel_has_nested_scroll,
        history_actions: outcome
            .history_actions
            .into_iter()
            .map(|action| match action {
                crate::engine::script::ScriptHistoryAction::Update {
                    url,
                    replace,
                    state,
                    scroll_y,
                } => HistoryAction::Update {
                    url,
                    replace,
                    state,
                    scroll_y,
                },
                crate::engine::script::ScriptHistoryAction::Traverse { delta } => {
                    HistoryAction::Traverse { delta }
                }
                crate::engine::script::ScriptHistoryAction::SetScrollRestoration { mode } => {
                    HistoryAction::SetScrollRestoration { mode }
                }
            })
            .collect(),
        history_traversal_ack: None,
        native_text_rejection: None,
        cookie_updates: outcome.cookie_updates,
        runtime_active,
        runtime_stopped: outcome.runtime_stopped,
        render_requested: outcome.render_requested,
        media,
    }
}

pub(super) fn style_report(style: StyleRefreshStats) -> StyleReport {
    StyleReport {
        invalidated_nodes: style.invalidated_nodes as u64,
        total_styles: style.total_styles as u64,
        recomputed_styles: style.recomputed_styles as u64,
        changed_styles: style.changed_styles as u64,
        removed_styles: style.removed_styles as u64,
        layout_changed: style.layout_changed,
        full_rebuild: style.full_rebuild,
        invalidation_fallbacks: style.invalidation_fallbacks,
    }
}

pub(super) fn micros(duration: Duration) -> u64 {
    duration.as_micros().min(u64::MAX as u128) as u64
}
