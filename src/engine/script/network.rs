//! Script-facing Fetch request translation and asynchronous completion delivery.

mod base64;
mod beacon;
pub(super) mod database_host;
pub(super) mod font_request;
mod local_image;
#[cfg(windows)]
pub(crate) mod peer_connections;
mod request;
pub(crate) mod response;
pub(super) mod websocket_host;
pub(super) use base64::decode_base64;
pub use database_host::ScriptDatabaseAction;
pub(super) use request::request_from_serialized;
pub use websocket_host::ScriptWebSocketAction;

use super::binding_helpers::{argument_id, argument_string, js_string};
use super::*;
use crate::fetch::{
    Body, CredentialsMode, FetchError, FetchErrorKind, FetchRequest, FetchResponse, RedirectMode,
    Referrer, ReferrerPolicy, RequestCache, RequestMode, ResponseType,
};
use crate::limits::MAX_RESPONSE_BODY_BYTES;
use serde::Serialize;

#[derive(Debug, Clone)]
pub enum ScriptFetchAction {
    Start { id: u32, request: Box<FetchRequest> },
    Beacon { request: Box<FetchRequest> },
    Abort { id: u32 },
    Consume { id: u32, total: u32 },
}

#[derive(Debug)]
pub enum ScriptFetchEvent {
    Head(Result<FetchResponse, FetchError>),
    Chunk(Vec<u8>),
    End,
    Abort(FetchError),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SerializedResponse {
    ok: bool,
    url: String,
    status: u16,
    status_text: &'static str,
    response_type: &'static str,
    redirected: bool,
    headers: Vec<(String, String)>,
    error_name: Option<&'static str>,
    error_message: Option<String>,
}

pub(super) fn network_host_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    match operation {
        "localImageAllowed" => local_image::allowed(args, state),
        "integrityVerify" => verify_integrity(args),
        "fetchStart" | "fontFetchStart" => start_fetch(operation, args, state),
        "beaconStart" => {
            argument_string(args, 1).and_then(|request| beacon::queue(&request, state))
        }
        "fetchBufferLimit" => Ok(JsValue::from(
            crate::limits::MAX_FETCH_STREAM_WINDOW_BYTES as u32,
        )),
        "fetchConsumed" => {
            let total = argument_id(args, 2);
            queue_for_fetch(args, state, |id| ScriptFetchAction::Consume { id, total })
        }
        "fetchAbort" => queue_for_fetch(args, state, |id| ScriptFetchAction::Abort { id }),
        _ => return Ok(None),
    }
    .map(Some)
}

fn verify_integrity(args: &[JsValue]) -> JsResult<JsValue> {
    let metadata = argument_string(args, 1)?;
    let bytes = args
        .get(2)
        .and_then(JsValue::as_bytes)
        .ok_or_else(|| type_error("integrity verification requires bytes"))?;
    let eligible = args.get(3).and_then(JsValue::as_boolean).unwrap_or(false);
    Ok(JsValue::Boolean(
        metadata.len() <= 16 * 1024
            && bytes.len() <= MAX_RESPONSE_BODY_BYTES
            && crate::fetch::integrity::verify(&metadata, bytes, eligible).is_ok(),
    ))
}

fn start_fetch(operation: &str, args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let serialized = argument_string(args, 1)?;
    let mut request = request_from_serialized(
        state
            .inherited_url
            .as_deref()
            .unwrap_or(&state.document_url),
        &serialized,
    )?;
    if operation == "fontFetchStart" {
        font_request::prepare(&mut request)?;
    }
    request.origin = Some(state.document_origin.clone());
    request.client = state.fetch_client;
    request.policy = state.policy.clone();
    let id = state
        .fetch_identifiers
        .borrow_mut()
        .allocate(state.document.id())?;
    state.pending_fetch_actions.push(ScriptFetchAction::Start {
        id,
        request: Box::new(request),
    });
    Ok(JsValue::from(id))
}

/// Queues an action for a fetch that this document started, and ignores any other fetch.
fn queue_for_fetch(
    args: &[JsValue],
    state: &mut HostState,
    action: impl FnOnce(u32) -> ScriptFetchAction,
) -> JsResult<JsValue> {
    let id = argument_id(args, 1);
    if state.fetch_identifiers.borrow().owner(id) == Some(state.document.id()) {
        state.pending_fetch_actions.push(action(id));
    }
    Ok(JsValue::undefined())
}

pub(super) fn deliver_completion(
    context: &mut Context,
    id: u32,
    result: Result<FetchResponse, FetchError>,
) -> JsResult<()> {
    match result {
        Ok(mut response) => {
            let bytes =
                std::mem::replace(&mut response.body, Body::from_bytes(Vec::new())).into_bytes();
            deliver_event(context, id, ScriptFetchEvent::Head(Ok(response)))?;
            if !bytes.is_empty() {
                deliver_event(context, id, ScriptFetchEvent::Chunk(bytes))?;
            }
            deliver_event(context, id, ScriptFetchEvent::End)
        }
        Err(error) => deliver_event(context, id, ScriptFetchEvent::Head(Err(error))),
    }
}

pub(super) fn deliver_event(
    context: &mut Context,
    id: u32,
    event: ScriptFetchEvent,
) -> JsResult<()> {
    match event {
        ScriptFetchEvent::Head(result) => {
            let metadata = serde_json::to_string(&serialized_response(result))
                .map_err(|error| JsNativeError::error().with_message(error.to_string()))?;
            call_network_hook(
                context,
                "__startFetch",
                &[JsValue::from(id), js_string(metadata)],
            )?;
        }
        ScriptFetchEvent::Chunk(bytes) => {
            let body = JsValue::Bytes(bytes);
            call_network_hook(context, "__pushFetch", &[JsValue::from(id), body])?;
        }
        ScriptFetchEvent::End => {
            call_network_hook(context, "__finishFetch", &[JsValue::from(id)])?;
        }
        ScriptFetchEvent::Abort(error) => {
            let name = if error.kind() == FetchErrorKind::Aborted {
                "AbortError"
            } else {
                "TypeError"
            };
            call_network_hook(
                context,
                "__abortFetch",
                &[
                    JsValue::from(id),
                    js_string(name.to_string()),
                    js_string(error.to_string()),
                ],
            )?;
        }
    }
    context.run_jobs()
}

fn serialized_response(result: Result<FetchResponse, FetchError>) -> SerializedResponse {
    match result {
        Ok(response) => SerializedResponse {
            ok: true,
            url: response.final_url().as_str().to_string(),
            status: response.status,
            status_text: status_text(response.status),
            response_type: response_type(response.response_type),
            redirected: response.url_list.len() > 1,
            headers: response
                .headers
                .iter()
                .map(|header| (header.name().to_string(), header.value().to_string()))
                .collect(),
            error_name: None,
            error_message: None,
        },
        Err(error) => SerializedResponse {
            ok: false,
            url: String::new(),
            status: 0,
            status_text: "",
            response_type: "error",
            redirected: false,
            headers: Vec::new(),
            error_name: Some(if error.kind() == FetchErrorKind::Aborted {
                "AbortError"
            } else {
                "TypeError"
            }),
            error_message: Some(error.to_string()),
        },
    }
}

fn call_network_hook(context: &mut Context, name: &str, arguments: &[JsValue]) -> JsResult<()> {
    context.call_global(name, arguments)?;
    Ok(())
}

fn response_type(response_type: ResponseType) -> &'static str {
    match response_type {
        ResponseType::Basic => "basic",
        ResponseType::Cors => "cors",
        ResponseType::Opaque => "opaque",
        ResponseType::OpaqueRedirect => "opaqueredirect",
    }
}

const STATUS_TEXTS: &[(u16, &str)] = &[
    (200, "OK"),
    (201, "Created"),
    (202, "Accepted"),
    (204, "No Content"),
    (206, "Partial Content"),
    (301, "Moved Permanently"),
    (302, "Found"),
    (303, "See Other"),
    (304, "Not Modified"),
    (307, "Temporary Redirect"),
    (308, "Permanent Redirect"),
    (400, "Bad Request"),
    (401, "Unauthorized"),
    (403, "Forbidden"),
    (404, "Not Found"),
    (405, "Method Not Allowed"),
    (408, "Request Timeout"),
    (409, "Conflict"),
    (410, "Gone"),
    (413, "Content Too Large"),
    (415, "Unsupported Media Type"),
    (418, "I'm a Teapot"),
    (422, "Unprocessable Content"),
    (429, "Too Many Requests"),
    (500, "Internal Server Error"),
    (502, "Bad Gateway"),
    (503, "Service Unavailable"),
    (504, "Gateway Timeout"),
];

fn status_text(status: u16) -> &'static str {
    STATUS_TEXTS
        .iter()
        .find(|(known, _)| *known == status)
        .map_or("", |(_, text)| text)
}

fn fetch_error(error: FetchError) -> JsError {
    type_error(error.to_string())
}

fn type_error(message: impl Into<String>) -> JsError {
    JsNativeError::typ().with_message(message.into()).into()
}
