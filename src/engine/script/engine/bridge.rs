use super::value::{JsError, JsErrorKind, JsNativeError, JsResult, JsValue};
use crate::engine::script::host_state::HostState;
use crate::engine::script::worker_host::WorkerHostState;
use std::cell::RefCell;
use std::rc::Weak;
use std::time::Instant;
mod errors;
use errors::{allocation_error, throw_error};
mod canvas_direct;
mod canvas_inspect;
mod change_count;
mod direct;
#[cfg(windows)]
mod gpu;
#[cfg(windows)]
mod gpu_numeric;
#[cfg(all(test, windows))]
mod gpu_numeric_tests;
#[cfg(windows)]
mod gpu_packet;
mod image_decode;
mod operation;
mod paint;
mod realm_answers;
mod trusted_types;
mod values;
mod worker;
pub(super) use values::{value_from_v8, value_to_v8};

pub(in crate::engine::script) enum HostBridge {
    Document(Weak<RefCell<HostState>>),
    Worker(Weak<RefCell<WorkerHostState>>),
}

impl HostBridge {
    fn policy_update_count(&self) -> Option<usize> {
        let Self::Document(host) = self else {
            return None;
        };
        Some(host.upgrade()?.borrow().pending_policy_updates.len())
    }

    pub(super) fn code_generation_allowed(&self) -> Option<bool> {
        match self {
            Self::Document(host) => {
                let host = host.upgrade()?;
                let host = host.borrow();
                Some(!host.sandbox.scripts_blocked && host.policy.allows_eval())
            }
            Self::Worker(host) => Some(host.upgrade()?.borrow().policy.allows_eval()),
        }
    }

    /// `arguments[0]` stands for the operation, which handlers get by name.
    pub(in crate::engine::script) fn dispatch(
        &self,
        operation: &str,
        arguments: &[JsValue],
    ) -> JsResult<JsValue> {
        match operation {
            "trustedTypesRequired" | "trustedTypeRequirements" | "trustedTypePolicyRefusals" => {
                self.trusted_types_answer(operation, arguments)
            }
            "cryptoRandomBytes" => super::crypto::random_bytes(arguments),
            "cryptoSecureContext" => self.has_secure_crypto().map(JsValue::from),
            "webGpuSecureContext" if !cfg!(windows) => Ok(JsValue::from(false)),
            "cacheStorageSecureContext"
            | "imageDecoderSecureContext"
            | "audioCodecSecureContext"
            | "videoCodecSecureContext"
            | "storageManagerSecureContext"
            | "mediaCapabilitiesSecureContext"
            | "webGpuSecureContext" => self.is_secure_context().map(JsValue::from),
            "cryptoSubtleAvailable" => Ok(JsValue::from(cfg!(target_os = "windows"))),
            "gamepadAvailable" => Ok(JsValue::from(cfg!(windows))),
            #[cfg(windows)]
            "gamepadPoll" => self.poll_gamepads(),
            #[cfg(target_os = "windows")]
            _ if operation.starts_with("cryptoSubtle") => {
                super::web_crypto::dispatch(operation, arguments)
            }
            _ => self.dispatch_to_host(operation, arguments),
        }
    }

    fn has_secure_crypto(&self) -> JsResult<bool> {
        let url = match self {
            Self::Document(host) => host
                .upgrade()
                .ok_or_else(inactive_host)?
                .borrow()
                .document_url
                .clone(),
            Self::Worker(host) => {
                let host = host.upgrade().ok_or_else(inactive_host)?;
                let state = host.borrow();
                if !state.creator_secure_context {
                    return Ok(false);
                }
                state.source_url.clone()
            }
        };
        Ok(super::crypto::trustworthy_url(&url))
    }

    fn is_secure_context(&self) -> JsResult<bool> {
        Ok(match self {
            Self::Document(host) => {
                let host = host.upgrade().ok_or_else(inactive_host)?;
                let state = host.borrow();
                // Secure Contexts also requires trustworthy ancestors. The frame
                // host has no ancestor-trust bit yet, so fail closed for embeds.
                !state.embedded && state.document_origin.is_potentially_trustworthy()
            }
            Self::Worker(host) => {
                let host = host.upgrade().ok_or_else(inactive_host)?;
                let state = host.borrow();
                state.creator_secure_context
                    && crate::fetch::Origin::parse(&state.source_url)
                        .is_ok_and(|origin| origin.is_potentially_trustworthy())
            }
        })
    }

    #[cfg(windows)]
    fn poll_gamepads(&self) -> JsResult<JsValue> {
        match self {
            Self::Document(_) => Ok(super::gamepad::poll()),
            Self::Worker(_) => Err(JsNativeError::typ()
                .with_message("Gamepads are not exposed in workers")
                .into()),
        }
    }

    fn dispatch_to_host(&self, operation: &str, arguments: &[JsValue]) -> JsResult<JsValue> {
        match self {
            Self::Document(host) => {
                let host = host.upgrade().ok_or_else(inactive_host)?;
                let mut host = host.borrow_mut();
                let started = host.host_call_profile.start();
                let result = crate::engine::script::host_call::dispatch_host_call(
                    operation, arguments, &mut host,
                );
                host.host_call_profile.record(operation, started);
                if operation == "webglCommand" {
                    host.host_call_profile
                        .record_webgl_command(arguments, started);
                }
                result
            }
            Self::Worker(host) => {
                let host = host.upgrade().ok_or_else(inactive_host)?;
                crate::engine::script::worker_host::dispatch_worker_host_call(
                    operation,
                    arguments,
                    &mut host.borrow_mut(),
                )
            }
        }
    }

    fn profile_start(&self) -> Option<Instant> {
        match self {
            Self::Document(host) => host
                .upgrade()
                .and_then(|host| host.borrow().host_call_profile.start()),
            Self::Worker(_) => None,
        }
    }

    fn profile_bridge(&self, operation: &str, started: Option<Instant>) {
        let Some(started) = started else {
            return;
        };
        if let Self::Document(host) = self
            && let Some(host) = host.upgrade()
        {
            host.borrow_mut()
                .host_call_profile
                .record(&format!("bridge::{operation}"), Some(started));
        }
    }
}

fn inactive_host() -> JsError {
    JsError {
        kind: JsErrorKind::Type,
        message: "browser host is not active".into(),
    }
}

pub(super) fn install_host_call(
    scope: &mut v8::PinScope<'_, '_>,
    context: v8::Local<v8::Context>,
) -> JsResult<()> {
    let function = v8::Function::new(scope, host_call_callback)
        .ok_or_else(|| allocation_error("host function"))?;
    let name = v8::String::new(scope, "__hostCall")
        .ok_or_else(|| allocation_error("host function name"))?;
    context
        .global(scope)
        .set(scope, name.into(), function.into())
        .filter(|set| *set)
        .ok_or_else(|| JsError {
            kind: JsErrorKind::Error,
            message: "install JavaScript host bridge".into(),
        })?;
    Ok(())
}

fn host_call_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut return_value: v8::ReturnValue,
) {
    let operation = operation::Operation::read(scope, arguments.get(0));
    let operation: &str = &operation;
    if direct::answer(scope, operation, &arguments, &mut return_value) {
        return;
    }
    if let Some(answer) = realm_answers::find(operation) {
        answer(scope, operation, arguments, return_value);
        return;
    }
    if matches!(
        operation,
        "navigate"
            | "navigateRequest"
            | "planFormNavigation"
            | "commitFormNavigation"
            | "fragmentNavigation"
    ) && !super::window_access::guard_navigation(scope)
    {
        return;
    }
    // Check lengths before copying untrusted strings into native allocations.
    if is_storage_access(operation) && exceeds_storage_limit(&arguments) {
        return_value.set(match operation {
            "storageSet" => v8::Boolean::new(scope, false).into(),
            "storageGet" => v8::null(scope).into(),
            _ => v8::undefined(scope).into(),
        });
        return;
    }
    call_bridge(scope, operation, &arguments, return_value);
}

fn is_storage_access(operation: &str) -> bool {
    matches!(operation, "storageGet" | "storageSet" | "storageRemove")
}

fn exceeds_storage_limit(arguments: &v8::FunctionCallbackArguments) -> bool {
    let units: usize = (2..arguments.length())
        .filter_map(|index| v8::Local::<v8::String>::try_from(arguments.get(index)).ok())
        .map(|value| value.length())
        .sum();
    units > crate::limits::MAX_STORAGE_BYTES_PER_ORIGIN
}

/// Converts the arguments and the result for an operation that the document or worker answers.
fn call_bridge(
    scope: &mut v8::PinScope,
    operation: &str,
    arguments: &v8::FunctionCallbackArguments,
    mut return_value: v8::ReturnValue,
) {
    let Some(bridge) = scope.get_current_context().get_slot::<HostBridge>() else {
        throw_error(
            scope,
            JsError {
                kind: JsErrorKind::Type,
                message: "browser host bridge is unavailable".into(),
            },
        );
        return;
    };
    let bridge_started = bridge.profile_start();
    let mut values = match read_values(scope, operation, arguments) {
        Ok(values) => values,
        Err(error) => {
            throw_error(scope, error);
            return;
        }
    };
    let result = host_answer(scope, &bridge, operation, &mut values);
    bridge.profile_bridge(operation, bridge_started);
    #[cfg(windows)]
    if operation == "webGpuDrain" {
        bridge.report_gpu_memory(scope);
    }
    match result {
        Ok(value) => return_value.set(value),
        Err(error) => throw_error(scope, error),
    }
}

/// The first value stands for the operation, which handlers get by name.
fn read_values(
    scope: &mut v8::PinScope,
    operation: &str,
    arguments: &v8::FunctionCallbackArguments,
) -> JsResult<Vec<JsValue>> {
    let is_storage = is_storage_access(operation);
    let mut values = Vec::with_capacity(arguments.length().max(1) as usize);
    values.push(JsValue::Undefined);
    for index in 1..arguments.length() {
        let value = arguments.get(index);
        values.push(if index >= 2 && is_storage {
            storage_value_from_v8(scope, value)?
        } else {
            value_from_v8(scope, value)?
        });
    }
    Ok(values)
}

fn host_answer<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    bridge: &HostBridge,
    operation: &str,
    values: &mut [JsValue],
) -> JsResult<v8::Local<'s, v8::Value>> {
    let routed = (operation == "intersectionGeometry")
        .then(|| super::frames::intersection_geometry(scope, values))
        .flatten();
    let policy_updates_before = matches!(
        operation,
        "appendChild" | "insertBefore" | "innerHtmlSet" | "innerHtmlAppend"
    )
    .then(|| bridge.policy_update_count())
    .flatten();
    let result = routed
        .map_or_else(|| bridge.dispatch_owned(operation, values), Ok)
        .and_then(|value| values::value_to_v8_owned(scope, value));
    // A dynamically inserted meta CSP takes effect before appendChild/insertBefore (or an
    // HTML-fragment setter) returns to author code. V8's string-code-generation gate must
    // follow that policy in this same task, not merely at the next parser checkpoint.
    if policy_updates_before.is_some_and(|before| {
        bridge
            .policy_update_count()
            .is_some_and(|after| after > before)
    }) && let Some(allowed) = bridge.compiles_any_string()
    {
        scope
            .get_current_context()
            .set_allow_generation_from_strings(allowed);
    }
    result
}

fn storage_value_from_v8(
    scope: &mut v8::PinScope,
    value: v8::Local<v8::Value>,
) -> JsResult<JsValue> {
    let value = v8::Local::<v8::String>::try_from(value).map_err(|_| JsError {
        kind: JsErrorKind::Type,
        message: "storage bridge requires already-converted DOMStrings".into(),
    })?;
    let mut units = vec![0; value.length()];
    value.write_v2(scope, 0, &mut units, v8::WriteFlags::empty());
    Ok(JsValue::Utf16(crate::storage::StorageString::from_units(
        units,
    )))
}
