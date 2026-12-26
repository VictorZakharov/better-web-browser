//! Runtime failure containment and host-outcome collection.

use super::*;

thread_local! {
    static LAST_PANIC_SITE: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub(crate) fn install_runtime_panic_hook() {
    std::panic::set_hook(Box::new(|information| {
        let site = information
            .location()
            .map(|location| {
                format!(
                    "{}:{}:{}",
                    location.file(),
                    location.line(),
                    location.column()
                )
            })
            .unwrap_or_else(|| "unknown source location".to_string());
        LAST_PANIC_SITE.with(|slot| *slot.borrow_mut() = Some(site));
    }));
}

pub(super) fn panic_detail(payload: Box<dyn std::any::Any + Send>) -> String {
    let detail = payload
        .downcast_ref::<&str>()
        .map(|message| (*message).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown evaluator panic".to_string());
    LAST_PANIC_SITE
        .with(|slot| slot.borrow_mut().take())
        .map_or(detail.clone(), |site| format!("{detail} at {site}"))
}

pub(super) fn stopped_runtime_outcome(detail: String) -> ScriptOutcome {
    ScriptOutcome {
        errors: vec![format!(
            "JavaScript runtime was stopped safely after an evaluator failure: {detail}"
        )],
        runtime_stopped: true,
        ..ScriptOutcome::default()
    }
}

pub(super) fn inactive_runtime_outcome() -> ScriptOutcome {
    ScriptOutcome {
        errors: vec!["JavaScript runtime is inactive because its document was cancelled".into()],
        runtime_stopped: true,
        ..ScriptOutcome::default()
    }
}

pub(super) fn lifecycle_error(message: &str) -> ScriptOutcome {
    ScriptOutcome {
        errors: vec![format!("JavaScript runtime lifecycle: {message}")],
        ..ScriptOutcome::default()
    }
}

pub(super) fn finish_host(
    mut outcome: ScriptOutcome,
    host: &Rc<RefCell<HostState>>,
) -> ScriptOutcome {
    let mut state = host.borrow_mut();
    state.task_started = None;
    state.user_input_active = false;
    let mutations = std::mem::take(&mut state.mutation_count);
    outcome.mutation_count += mutations;
    outcome.unrendered_mutation_count += std::mem::take(&mut state.unrendered_mutation_count);
    outcome.executed = outcome.executed.max(std::mem::take(&mut state.executed));
    outcome.console.append(&mut state.console);
    outcome.diagnostics.append(&mut state.diagnostics);
    state.append_host_call_diagnostics(&mut outcome.diagnostics);
    if let Some(url) = state.navigation_url.take() {
        outcome.navigation_url = Some(url);
        outcome.navigation_options = std::mem::take(&mut state.navigation_options);
    }
    outcome.viewport_scroll_y = state.viewport_scroll_y.take();
    outcome.history_actions.append(&mut state.history_actions);
    outcome.cookie_updates.append(&mut state.cookie_updates);
    outcome.storage_updates.append(&mut state.storage_updates);
    outcome
        .policy_updates
        .append(&mut state.pending_policy_updates);
    outcome
        .fetch_actions
        .append(&mut state.pending_fetch_actions);
    // The synchronous Beacon budget covers this realm's unsent action batch. Once the
    // actions are handed to the renderer's Fetch queue, a later task may enqueue again;
    // otherwise a long-lived page would exhaust its quota permanently after 64 KiB.
    state.beacon_queued_bytes = 0;
    state.beacon_queued_count = 0;
    outcome
        .websocket_actions
        .append(&mut state.pending_websocket_actions);
    outcome
        .database_actions
        .append(&mut state.pending_database_actions);
    outcome
        .speech_actions
        .append(&mut state.pending_speech_actions);
    outcome
        .notification_actions
        .append(&mut state.pending_notification_actions);
    outcome
        .protocol_handler_actions
        .append(&mut state.pending_protocol_handler_actions);
    outcome
        .clipboard_actions
        .append(&mut state.pending_clipboard_actions);
    outcome
        .credential_actions
        .append(&mut state.pending_credential_actions);
    outcome
        .device_actions
        .append(&mut state.pending_device_actions);
    outcome
        .file_picker_actions
        .append(&mut state.pending_file_picker_actions);
    outcome
        .selection_actions
        .append(&mut state.pending_selection_actions);
    outcome
        .permission_actions
        .append(&mut state.pending_permission_actions);
    outcome
        .geolocation_actions
        .append(&mut state.pending_geolocation_actions);
    outcome
        .media_device_actions
        .append(&mut state.pending_media_device_actions);
    outcome
        .sensor_actions
        .append(&mut state.pending_sensor_actions);
    outcome
        .broadcast_actions
        .append(&mut state.pending_broadcast_actions);
    outcome
        .worker_actions
        .append(&mut state.pending_worker_actions);
    outcome
        .fullscreen_actions
        .append(&mut state.pending_fullscreen_actions);
    outcome
        .wake_lock_actions
        .append(&mut state.pending_wake_lock_actions);
    outcome
        .pointer_lock_actions
        .append(&mut state.pending_pointer_lock_actions);
    outcome
        .media_actions
        .append(&mut state.pending_media_actions);
    outcome
        .graph_audio_actions
        .append(&mut state.pending_graph_audio_actions);
    outcome.font_actions.append(&mut state.pending_font_actions);
    let scope = state.timers.take_render_scope();
    outcome.merge_render_request(scope.is_some(), scope);
    outcome.invalidation.merge_conservatively(
        state.pending_invalidation.take(mutations),
        state.document.id(),
    );
    outcome
}
