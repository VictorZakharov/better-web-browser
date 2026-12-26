//! Script-to-browser Web Authentication bridge. The renderer never sees the system prompt.

use super::super::binding_helpers::{argument_string, js_string};
use super::super::types::ScriptCredentialAction;
use super::super::*;
use crate::renderer_protocol::{
    CredentialAction, CredentialError, CredentialRequest, CredentialUpdate, CredentialValue,
    DocumentId, MAX_CREDENTIAL_PAYLOAD_BYTES,
};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

mod public_key;

const MAX_CREDENTIAL_ACTIONS_PER_TASK: usize = 32;

pub(super) fn dispatch(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let secure = state.document_origin.is_potentially_trustworthy();
    if operation == "credentialContext" {
        // Permissions Policy cannot delegate public-key credentials to a frame yet, so a frame
        // has the interface and is refused.
        let context = match (secure, state.embedded) {
            (false, _) => "none",
            (true, true) => "frame",
            (true, false) => "top",
        };
        return Ok(Some(js_string(context.to_string())));
    }
    if operation != "credentialRequest" {
        return Ok(None);
    }
    if !secure || state.embedded {
        return Err(JsNativeError::typ()
            .with_message("Credentials require a secure top-level document")
            .into());
    }
    if state.pending_credential_actions.len() >= MAX_CREDENTIAL_ACTIONS_PER_TASK {
        return Err(JsNativeError::range()
            .with_message("Credential task queue limit exceeded")
            .into());
    }
    let payload = argument_string(args, 1)?;
    if payload.len() > MAX_CREDENTIAL_PAYLOAD_BYTES {
        return Err(JsNativeError::range()
            .with_message("Credential options exceed the browser limit")
            .into());
    }
    let action: CredentialAction = serde_json::from_str(&payload)
        .map_err(|_| JsNativeError::typ().with_message("Invalid credential options"))?;
    let mut request = CredentialRequest {
        document: DocumentId::new(1).expect("nonzero protocol document"),
        request_id: 1,
        client: state.fetch_client,
        action,
    };
    request.validate().map_err(|_| {
        JsNativeError::typ().with_message("Credential options exceed the browser limits")
    })?;
    // A cancellation has no reply of its own, so it does not hold an identifier.
    if !matches!(request.action, CredentialAction::Cancel { .. }) {
        request.request_id = u64::from(
            state
                .fetch_identifiers
                .borrow_mut()
                .allocate(state.document.id())?,
        );
    }
    state
        .pending_credential_actions
        .push(ScriptCredentialAction {
            request_id: request.request_id,
            client: request.client,
            action: request.action,
        });
    Ok(Some(JsValue::from(request.request_id as u32)))
}

pub(in crate::engine::script) fn deliver_event(
    context: &mut Context,
    update: &CredentialUpdate,
) -> JsResult<()> {
    let mut payload = serde_json::json!({ "id": update.request_id });
    match &update.result {
        Ok(value) => {
            payload["value"] = serde_json::to_value(value).unwrap_or_default();
            if let CredentialValue::Created {
                authenticator_data, ..
            } = value
                && let Some(key) = public_key::read(&authenticator_data.0)
            {
                payload["value"]["algorithm"] = key.algorithm.into();
                payload["value"]["publicKey"] = key
                    .subject_public_key_info
                    .map(|bytes| URL_SAFE_NO_PAD.encode(bytes))
                    .into();
            }
        }
        Err(error) => {
            let (name, message) = match error {
                CredentialError::NotAllowed => (
                    "NotAllowedError",
                    "The operation was cancelled, timed out or is not allowed here",
                ),
                CredentialError::Security => (
                    "SecurityError",
                    "The relying party ID is not a registrable domain suffix of this site",
                ),
                CredentialError::InvalidState => (
                    "InvalidStateError",
                    "The authenticator already holds a credential for this account",
                ),
                CredentialError::NotSupported => (
                    "NotSupportedError",
                    "Windows or the authenticator does not support these options",
                ),
                CredentialError::Constraint => (
                    "ConstraintError",
                    "The authenticator cannot meet a required option",
                ),
                CredentialError::Unknown => ("UnknownError", "The authenticator failed"),
            };
            payload["error"] = name.into();
            payload["message"] = message.into();
        }
    }
    context.call_global(
        "__receiveCredentialUpdate",
        &[js_string(payload.to_string())],
    )?;
    context.run_jobs()
}
