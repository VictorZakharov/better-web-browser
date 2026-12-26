//! Top-level document BroadcastChannel intents; the browser owns membership.

use super::*;
use crate::engine::script::types::ScriptBroadcastAction;
use crate::renderer_protocol::BroadcastOperation;

const MAX_ACTIONS_PER_TASK: usize = 256;
const MAX_ACTIVE_CHANNELS: usize = 128;
// Keep a producer's synchronous outbound batch below the browser/renderer
// delivery buffers so a same-tab receiver cannot deadlock behind its sender.
const MAX_POST_BYTES_PER_TASK: usize = 512 * 1024;

pub(super) fn dispatch(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let operation = match operation {
        "broadcastAvailable" => return Ok(Some(JsValue::from(available(state)))),
        "broadcastOpen" => BroadcastOperation::Open {
            name: argument_string(args, 2)?,
        },
        "broadcastPost" => BroadcastOperation::Post {
            serialized: argument_string(args, 2)?,
        },
        "broadcastClose" => BroadcastOperation::Close,
        _ => return Ok(None),
    };
    queue(u64::from(argument_id(args, 1)), operation, state)?;
    Ok(Some(JsValue::undefined()))
}

fn queue(channel_id: u64, operation: BroadcastOperation, state: &mut HostState) -> JsResult<()> {
    if !available(state) {
        return Err(JsNativeError::typ()
            .with_message(
                "BroadcastChannel requires an active top-level document with a tuple origin",
            )
            .into());
    }
    if channel_id == 0 {
        return Err(JsNativeError::range()
            .with_message("Invalid BroadcastChannel identifier")
            .into());
    }
    let command = crate::renderer_protocol::BroadcastCommand {
        document: crate::renderer_protocol::DocumentId::new(1).expect("nonzero protocol document"),
        channel_id,
        operation,
    };
    command
        .validate()
        .map_err(|error| JsNativeError::range().with_message(error.to_string()))?;
    let operation = command.operation;
    if matches!(operation, BroadcastOperation::Close)
        && !state.active_broadcast_channels.contains(&channel_id)
    {
        return Ok(());
    }
    check_limits(channel_id, &operation, state)?;
    match &operation {
        BroadcastOperation::Open { .. } => {
            state.active_broadcast_channels.insert(channel_id);
        }
        BroadcastOperation::Close => {
            state.active_broadcast_channels.remove(&channel_id);
        }
        BroadcastOperation::Post { .. } => {}
    }
    state.pending_broadcast_actions.push(ScriptBroadcastAction {
        channel_id,
        operation,
    });
    Ok(())
}

fn check_limits(
    channel_id: u64,
    operation: &BroadcastOperation,
    state: &HostState,
) -> JsResult<()> {
    match operation {
        BroadcastOperation::Open { .. } => check_open(channel_id, state)?,
        BroadcastOperation::Post { serialized } => check_post(channel_id, serialized, state)?,
        // Leaving is always possible.
        BroadcastOperation::Close => return Ok(()),
    }
    if state
        .pending_broadcast_actions
        .iter()
        .filter(|pending| !matches!(&pending.operation, BroadcastOperation::Close))
        .count()
        >= MAX_ACTIONS_PER_TASK
    {
        return Err(JsNativeError::range()
            .with_message("BroadcastChannel action limit reached")
            .into());
    }
    Ok(())
}

fn check_open(channel_id: u64, state: &HostState) -> JsResult<()> {
    if state.active_broadcast_channels.contains(&channel_id)
        || state.active_broadcast_channels.len() >= MAX_ACTIVE_CHANNELS
    {
        return Err(JsNativeError::range()
            .with_message("BroadcastChannel membership limit reached")
            .into());
    }
    Ok(())
}

fn check_post(channel_id: u64, serialized: &str, state: &HostState) -> JsResult<()> {
    if !state.active_broadcast_channels.contains(&channel_id) {
        return Err(JsNativeError::range()
            .with_message("Unknown BroadcastChannel identifier")
            .into());
    }
    let task_bytes = state
        .pending_broadcast_actions
        .iter()
        .filter_map(|pending| match &pending.operation {
            BroadcastOperation::Post { serialized } => Some(serialized.len()),
            _ => None,
        })
        .sum::<usize>();
    if task_bytes.saturating_add(serialized.len()) > MAX_POST_BYTES_PER_TASK {
        return Err(JsNativeError::range()
            .with_message("BroadcastChannel task message budget reached")
            .into());
    }
    Ok(())
}

fn available(state: &HostState) -> bool {
    !state.embedded
        && state.fetch_client.id == 0
        && !state.fetch_client.opaque
        && crate::storage::storage_origin(&state.document_url).is_ok()
}
