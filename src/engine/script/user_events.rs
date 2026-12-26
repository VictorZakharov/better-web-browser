//! Trusted native-event dispatch into one retained document realm.

use super::*;
mod payload;
use payload::payload;

pub(super) fn dispatch(
    context: &mut Context,
    host: &Rc<RefCell<HostState>>,
    event: UserInputEvent,
) -> UserInputResult {
    host.borrow_mut().begin_task();
    let user_initiated = matches!(
        &event,
        UserInputEvent::Pointer {
            phase: "down" | "up" | "activate",
            ..
        } | UserInputEvent::Keyboard { phase: "down", .. }
    );
    note_activation(&mut host.borrow_mut(), &event, user_initiated);
    let mut outcome = ScriptOutcome::default();
    if must_notify_audio(&mut host.borrow_mut())
        && let Err(error) = context.call_global("__notifyAudioActivation", &[])
    {
        outcome
            .errors
            .push(format!("Web Audio activation callback: {error}"));
    }
    let native_text = matches!(event, UserInputEvent::NativeText { .. });
    let payload = payload(host, &event);
    let verdict = if native_text {
        deliver_native_text(context, &payload)
    } else {
        deliver(context, &payload)
    };
    let allowed = verdict.map_err(|error| outcome.errors.push(error)).ok();
    if let Err(error) = context.run_jobs() {
        outcome
            .errors
            .push(format!("dispatch trusted user input promise jobs: {error}"));
    }
    super::module_lifecycle::drain(context, host, &mut outcome);
    // A canceled beforeinput may queue Promise jobs that write a different
    // value/selection. Snapshot only after that checkpoint so the generation-
    // scoped Win32 rollback uses the final renderer-owned DOM state.
    let rejected_text = if native_text && allowed == Some(false) {
        native_text_rollback(context, &payload)
            .map_err(|error| {
                outcome
                    .errors
                    .push(format!("native text rollback snapshot: {error}"));
            })
            .ok()
    } else {
        None
    };
    if user_initiated && host.borrow().navigation_url.is_some() {
        host.borrow_mut().navigation_options.user_initiated = true;
    }
    host.borrow_mut().user_input_active = false;
    UserInputResult {
        outcome,
        default_allowed: allowed == Some(true),
        rejected_text,
    }
}

/// Opens the window in which script counts as run by the user.
fn note_activation(state: &mut HostState, event: &UserInputEvent, user_initiated: bool) {
    state.user_input_active = user_initiated;
    let starts_activation = matches!(
        event,
        UserInputEvent::Pointer {
            phase: "down" | "activate",
            ..
        } | UserInputEvent::Keyboard { phase: "down", .. }
    );
    // A pointer-up click shares the pointer-down activation, even though
    // native down/up are delivered as separate renderer input messages.
    if starts_activation {
        state.file_picker_activation_consumed = false;
    }
}

/// Whether Web Audio still has to learn of the document's first activation.
fn must_notify_audio(state: &mut HostState) -> bool {
    let notify = state.audio_activated && !state.audio_activation_notified;
    state.audio_activation_notified |= notify;
    notify
}

/// Dispatches the event to script. Returns whether its default action may follow.
fn deliver(context: &mut Context, payload: &serde_json::Value) -> Result<bool, String> {
    evaluate(context, &dispatch_call(payload)).map(|value| value.to_boolean())
}

fn deliver_native_text(context: &mut Context, payload: &serde_json::Value) -> Result<bool, String> {
    let call = format!("JSON.stringify({})", dispatch_call(payload));
    let [allowed] = evaluate(context, &call)?
        .to_string(context)
        .ok()
        .and_then(|text| serde_json::from_str::<[bool; 1]>(&text.to_std_string_escaped()).ok())
        .ok_or("invalid native text dispatch verdict")?;
    Ok(allowed)
}

fn dispatch_call(payload: &serde_json::Value) -> String {
    format!(
        "document.__dispatchNativeInput({})",
        serde_json::to_string(payload).unwrap_or_else(|_| "null".into())
    )
}

fn evaluate(context: &mut Context, call: &str) -> Result<JsValue, String> {
    context
        .eval(Source::from_bytes(call))
        .map_err(|error| format!("dispatch trusted user input: {error}"))
}

fn native_text_rollback(
    context: &mut Context,
    payload: &serde_json::Value,
) -> Result<super::types::RejectedTextEdit, String> {
    let target = payload
        .get("target")
        .and_then(serde_json::Value::as_u64)
        .ok_or("native text target is missing")?;
    let call = format!("JSON.stringify(document.__nativeTextSnapshot({target}))");
    let serialized = context
        .eval(Source::from_bytes(&call))
        .map_err(|error| error.to_string())?
        .to_string(context)
        .map_err(|error| error.to_string())?
        .to_std_string_escaped();
    parse_snapshot(&serialized)
}

fn parse_snapshot(serialized: &str) -> Result<super::types::RejectedTextEdit, String> {
    let fields: serde_json::Value =
        serde_json::from_str(serialized).map_err(|error| error.to_string())?;
    let fields = fields.as_array().ok_or("snapshot is not an array")?;
    if fields.len() != 3 {
        return Err("snapshot field count is invalid".into());
    }
    let value = fields[0].as_str().ok_or("snapshot value is invalid")?;
    let start = fields[1].as_u64().ok_or("snapshot start is invalid")?;
    let end = fields[2].as_u64().ok_or("snapshot end is invalid")?;
    let start = u32::try_from(start).map_err(|error| error.to_string())?;
    let end = u32::try_from(end).map_err(|error| error.to_string())?;
    if !fits_native_text(value, start, end) {
        return Err("snapshot exceeds native text IPC bounds".into());
    }
    Ok(super::types::RejectedTextEdit {
        value: value.to_owned(),
        selection_start: start,
        selection_end: end,
    })
}

fn fits_native_text(value: &str, start: u32, end: u32) -> bool {
    value.len() <= crate::limits::MAX_RENDERER_TEXT_INPUT_BYTES
        && start <= end
        && usize::try_from(end).unwrap_or(usize::MAX) <= value.encode_utf16().count()
}
