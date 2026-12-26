//! Fetch and origin-storage requests that a worker sends to the browser.
use super::*;

const MAX_WORKER_DATABASE_ACTIONS: usize = 64;
const MAX_WORKER_DATABASE_ACTION_BYTES: usize = 8 * 1024 * 1024;

pub(super) fn dispatch(
    operation: &str,
    args: &[JsValue],
    state: &mut WorkerHostState,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "fetchStart" | "fontFetchStart" => start_fetch(operation, args, state)?,
        "fetchBufferLimit" => JsValue::from(crate::limits::MAX_FETCH_STREAM_WINDOW_BYTES as u32),
        "fetchConsumed" => {
            state.fetch_actions.push(ScriptFetchAction::Consume {
                id: argument_id(args, 1),
                total: argument_id(args, 2),
            });
            JsValue::undefined()
        }
        "fetchAbort" => {
            state.fetch_actions.push(ScriptFetchAction::Abort {
                id: argument_id(args, 1),
            });
            JsValue::undefined()
        }
        "databaseRequest" => queue_database_request(args, state)?,
        _ => return Ok(None),
    };
    Ok(Some(value))
}

fn start_fetch(
    operation: &str,
    args: &[JsValue],
    state: &mut WorkerHostState,
) -> JsResult<JsValue> {
    let serialized = argument_string(args, 1)?;
    let mut request = super::network::request_from_serialized(&state.source_url, &serialized)?;
    if operation == "fontFetchStart" {
        super::network::font_request::prepare(&mut request)?;
    }
    request.policy = state.policy.clone();
    state
        .policy
        .check_request(request.destination, request.url.as_str(), 0)
        .map_err(|error| JsNativeError::typ().with_message(error.to_string()))?;
    let id = state.next_fetch_id;
    state.next_fetch_id = state.next_fetch_id.checked_add(1).ok_or_else(|| {
        JsNativeError::range().with_message("Worker Fetch identifiers were exhausted")
    })?;
    state.fetch_actions.push(ScriptFetchAction::Start {
        id,
        request: Box::new(request),
    });
    Ok(JsValue::from(id))
}

fn queue_database_request(args: &[JsValue], state: &mut WorkerHostState) -> JsResult<JsValue> {
    let payload = argument_string(args, 1)?;
    if payload.len() > crate::limits::MAX_INDEXED_DB_IPC_BYTES {
        return Err(JsNativeError::range()
            .with_message("Origin-storage request exceeds the browser limit")
            .into());
    }
    let queued_bytes: usize = state
        .database_actions
        .iter()
        .map(|action| action.payload.len())
        .sum();
    if state.database_actions.len() >= MAX_WORKER_DATABASE_ACTIONS
        || queued_bytes.saturating_add(payload.len()) > MAX_WORKER_DATABASE_ACTION_BYTES
    {
        return Err(JsNativeError::range()
            .with_message("Worker origin-storage task queue limit exceeded")
            .into());
    }
    let id = state.next_database_id;
    state.next_database_id = id.checked_add(1).ok_or_else(|| {
        JsNativeError::range().with_message("Worker origin-storage identifiers were exhausted")
    })?;
    state
        .database_actions
        .push(super::network::ScriptDatabaseAction {
            id,
            // The renderer worker thread replaces this with its browser-committed client.
            client: crate::fetch::RequestClient::default(),
            payload,
        });
    Ok(JsValue::from(id))
}
