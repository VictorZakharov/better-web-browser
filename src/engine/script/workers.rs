//! Main-realm dedicated-worker actions and asynchronous event delivery.

use super::binding_helpers::{argument_id, argument_string, js_string};
use super::*;
use crate::fetch::{CredentialsMode, RequestDestination};
use serde::Deserialize;

#[derive(Debug, Clone)]
pub enum ScriptWorkerAction {
    Start {
        id: u32,
        url: String,
        kind: ScriptKind,
        name: String,
        credentials: CredentialsMode,
        document_url: String,
        creator_secure_context: bool,
        client: crate::fetch::RequestClient,
        worker_client: crate::fetch::RequestClient,
        /// Set for a `blob:` worker, whose script never goes through the network.
        local_script: Option<LocalWorkerScript>,
    },
    PostMessage {
        id: u32,
        serialized: super::worker_message::WorkerMessage,
    },
    PortPostMessage {
        id: u32,
        endpoint: u32,
        serialized: String,
    },
    PortClose {
        id: u32,
        endpoint: u32,
    },
    Terminate {
        id: u32,
    },
    /// A message to the browser about a shared or service worker.
    Service {
        channel: u32,
        client: crate::fetch::RequestClient,
        payload: String,
    },
}

/// The script of a worker that was made from a `blob:` URL.
///
/// Such a worker has its creator's policy and origin, so its requests are made as the creator's.
/// https://html.spec.whatwg.org/multipage/browsers.html#determining-navigation-params-policy-container
#[derive(Debug, Clone)]
pub struct LocalWorkerScript {
    pub source: String,
    pub policy: std::sync::Arc<crate::fetch::csp::PolicyContainer>,
}

#[derive(Deserialize)]
struct WorkerOptions {
    #[serde(default = "classic_worker_type", rename = "type")]
    worker_type: String,
    #[serde(default)]
    name: String,
    #[serde(default = "same_origin_credentials")]
    credentials: String,
}

fn classic_worker_type() -> String {
    "classic".into()
}

fn same_origin_credentials() -> String {
    "same-origin".into()
}

pub(super) fn worker_host_call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let answer = match operation {
        "workerStart" => start_worker(args, state),
        "workerServiceSend" => worker_service_send(args, state),
        "serviceWorkerContext" => Ok(service_worker_context(state)),
        "workerPostMessage" => post_to_worker(args, state),
        "workerPortPostMessage" => post_to_worker_port(args, state),
        "workerPortClose" => Ok(close_worker_port(args, state)),
        "workerTerminate" => Ok(terminate_worker(args, state)),
        _ => return Ok(None),
    };
    answer.map(Some)
}

fn start_worker(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let url = state.resolved_url(&argument_string(args, 1)?);
    if state
        .policy
        .check_request(RequestDestination::Worker, &url, 0)
        .is_err()
    {
        return Err(JsNativeError::typ()
            .with_message("Content Security Policy blocked Worker script")
            .into());
    }
    let options: WorkerOptions =
        serde_json::from_str(&argument_string(args, 2)?).map_err(|error| {
            JsNativeError::typ().with_message(format!("invalid Worker options: {error}"))
        })?;
    let kind = worker_script_kind(&options.worker_type)?;
    let credentials = worker_credentials(&options.credentials)?;
    let id = state
        .worker_identifiers
        .borrow_mut()
        .allocate(state.document.id())?;
    let local_script = args
        .get(3)
        .is_some_and(JsValue::to_boolean)
        .then(|| argument_string(args, 4))
        .transpose()?
        .map(|source| LocalWorkerScript {
            source,
            policy: state.policy.clone(),
        });
    let worker_client = if local_script.is_some() {
        state.fetch_client
    } else {
        worker_client(state, id)?
    };
    state
        .pending_worker_actions
        .push(ScriptWorkerAction::Start {
            id,
            url,
            kind,
            name: options.name,
            credentials,
            document_url: state
                .inherited_url
                .as_ref()
                .unwrap_or(&state.document_url)
                .clone(),
            creator_secure_context: is_secure_unembedded_context(state),
            client: state.fetch_client,
            worker_client,
            local_script,
        });
    Ok(JsValue::from(id))
}

fn worker_script_kind(text: &str) -> JsResult<ScriptKind> {
    match text {
        "classic" => Ok(ScriptKind::Classic),
        "module" => Ok(ScriptKind::Module),
        other => Err(JsNativeError::typ()
            .with_message(format!("unsupported Worker type `{other}`"))
            .into()),
    }
}

fn worker_credentials(text: &str) -> JsResult<CredentialsMode> {
    match text {
        "omit" => Ok(CredentialsMode::Omit),
        "same-origin" => Ok(CredentialsMode::SameOrigin),
        "include" => Ok(CredentialsMode::Include),
        other => Err(JsNativeError::typ()
            .with_message(format!("unsupported Worker credentials `{other}`"))
            .into()),
    }
}

fn worker_client(state: &HostState, id: u32) -> JsResult<crate::fetch::RequestClient> {
    // Keep Worker clients outside the u32 child-frame client namespace.
    // Both counters are bounded by their owning document and broker quotas.
    let parent_id = u32::try_from(state.fetch_client.id)
        .ok()
        .filter(|id| *id < 0x8000_0000)
        .ok_or_else(|| JsNativeError::range().with_message("Worker client identifier exhausted"))?;
    Ok(crate::fetch::RequestClient {
        id: (1_u64 << 63) | (u64::from(parent_id) << 32) | u64::from(id),
        opaque: state.fetch_client.opaque,
    })
}

/// Secure Contexts requires both a trustworthy Worker origin and
/// a secure owner. Until ancestor trust is tracked, embedded
/// documents fail closed just like their Window caches binding.
fn is_secure_unembedded_context(state: &HostState) -> bool {
    !state.embedded
        && !state.fetch_client.opaque
        && state.document_origin.is_potentially_trustworthy()
}

/// The controller's record, or `null`. An empty reply means this document has no service
/// workers: they need a secure context, and a frame's ancestors are not checked yet.
fn service_worker_context(state: &HostState) -> JsValue {
    let available = is_secure_unembedded_context(state) && state.document_url.starts_with("http");
    js_string(if !available {
        String::new()
    } else if state.service_worker_controller.is_empty() {
        "null".into()
    } else {
        state.service_worker_controller.clone()
    })
}

fn owns_worker(state: &HostState, id: u32) -> bool {
    state.worker_identifiers.borrow().owner(id) == Some(state.document.id())
}

fn post_to_worker(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let id = argument_id(args, 1);
    if owns_worker(state, id) {
        state
            .pending_worker_actions
            .push(ScriptWorkerAction::PostMessage {
                id,
                serialized: argument_string(args, 2)?.into(),
            });
    }
    Ok(JsValue::undefined())
}

fn post_to_worker_port(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let id = argument_id(args, 1);
    if owns_worker(state, id) {
        state
            .pending_worker_actions
            .push(ScriptWorkerAction::PortPostMessage {
                id,
                endpoint: argument_id(args, 2),
                serialized: argument_string(args, 3)?,
            });
    }
    Ok(JsValue::undefined())
}

fn close_worker_port(args: &[JsValue], state: &mut HostState) -> JsValue {
    let id = argument_id(args, 1);
    if owns_worker(state, id) {
        state
            .pending_worker_actions
            .push(ScriptWorkerAction::PortClose {
                id,
                endpoint: argument_id(args, 2),
            });
    }
    JsValue::undefined()
}

fn terminate_worker(args: &[JsValue], state: &mut HostState) -> JsValue {
    let id = argument_id(args, 1);
    if owns_worker(state, id) {
        state.worker_identifiers.borrow_mut().finish(id);
        state
            .pending_worker_actions
            .push(ScriptWorkerAction::Terminate { id });
    }
    JsValue::undefined()
}

fn worker_service_send(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    let payload = argument_string(args, 2)?;
    if payload.len() > crate::renderer_protocol::MAX_WORKER_SERVICE_PAYLOAD_BYTES {
        return Err(JsNativeError::range()
            .with_message("The worker message exceeds the browser limit")
            .into());
    }
    let mut identifiers = state.fetch_identifiers.borrow_mut();
    let channel = match argument_id(args, 1) {
        0 => identifiers.allocate(state.document.id())?,
        channel if identifiers.owner(channel) == Some(state.document.id()) => channel,
        _ => {
            return Err(JsNativeError::typ()
                .with_message("Unknown worker channel")
                .into());
        }
    };
    drop(identifiers);
    state
        .pending_worker_actions
        .push(ScriptWorkerAction::Service {
            channel,
            client: state.fetch_client,
            payload,
        });
    Ok(JsValue::from(channel))
}

pub(super) fn deliver_worker_service(
    context: &mut Context,
    channel: u32,
    payload: String,
) -> JsResult<()> {
    context.call_global(
        "__receiveWorkerService",
        &[JsValue::from(channel), js_string(payload)],
    )?;
    context.run_jobs()
}

pub(super) fn deliver_worker_event(
    context: &mut Context,
    id: u32,
    event: Result<super::worker_message::WorkerMessage, String>,
) -> JsResult<()> {
    let (kind, payload, packet) = match event {
        Ok(message) => ("message", message.as_str().to_owned(), message),
        Err(error) => ("error", error, "null".into()),
    };
    context.call_worker_hook(
        "__completeWorkerEvent",
        &[
            JsValue::from(id),
            js_string(kind.to_string()),
            js_string(payload),
        ],
        packet,
    )?;
    context.run_jobs()
}

pub(super) fn deliver_worker_port_event(
    context: &mut Context,
    id: u32,
    endpoint: u32,
    event: Option<String>,
) -> JsResult<()> {
    let closed = event.is_none();
    context.call_global(
        "__completeWorkerPortEvent",
        &[
            JsValue::from(id),
            JsValue::from(endpoint),
            js_string(event.unwrap_or_default()),
            JsValue::from(closed),
        ],
    )?;
    context.run_jobs()
}
