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
        if operation == "cryptoRandomBytes" {
            return super::crypto::random_bytes(arguments);
        }
        if operation == "cryptoSecureContext" {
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
                        return Ok(JsValue::from(false));
                    }
                    state.source_url.clone()
                }
            };
            return Ok(JsValue::from(super::crypto::trustworthy_url(&url)));
        }
        if matches!(
            operation,
            "cacheStorageSecureContext"
                | "imageDecoderSecureContext"
                | "audioCodecSecureContext"
                | "videoCodecSecureContext"
                | "storageManagerSecureContext"
                | "mediaCapabilitiesSecureContext"
                | "webGpuSecureContext"
        ) {
            if operation == "webGpuSecureContext" && !cfg!(windows) {
                return Ok(JsValue::from(false));
            }
            let secure = match self {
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
            };
            return Ok(JsValue::from(secure));
        }
        if operation == "cryptoSubtleAvailable" {
            return Ok(JsValue::from(cfg!(target_os = "windows")));
        }
        if operation == "gamepadAvailable" {
            return Ok(JsValue::from(cfg!(windows)));
        }
        #[cfg(windows)]
        if operation == "gamepadPoll" {
            return match self {
                Self::Document(_) => Ok(super::gamepad::poll()),
                Self::Worker(_) => Err(JsNativeError::typ()
                    .with_message("Gamepads are not exposed in workers")
                    .into()),
            };
        }
        #[cfg(target_os = "windows")]
        if operation.starts_with("cryptoSubtle") {
            return super::web_crypto::dispatch(operation, arguments);
        }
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
    if matches!(
        operation,
        "canvasPaintPaths"
            | "canvasPaintLater"
            | "canvasDrawImage"
            | "canvasSettle"
            | "canvasArcPointsDirect"
    ) {
        canvas_direct::dispatch(scope, operation, arguments, return_value);
        return;
    }
    if matches!(operation, "canvasDecodeStart" | "canvasDecodeTake") {
        image_decode::dispatch(scope, operation, arguments, return_value);
        return;
    }
    if operation == "nodeChangeCounts" {
        change_count::dispatch(scope, return_value);
        return;
    }
    if operation == "canvasBitmapHasHiddenRgb" {
        canvas_inspect::dispatch(scope, arguments, return_value);
        return;
    }
    #[cfg(windows)]
    if operation == "webglCommandPacket" {
        gpu_packet::dispatch(scope, arguments, return_value);
        return;
    }
    #[cfg(windows)]
    if operation == "webglCommandValues" {
        gpu_numeric::dispatch(scope, arguments, return_value);
        return;
    }
    if matches!(operation, "workerPostMessageValue" | "workerPostValue") {
        worker::dispatch(scope, operation, arguments, return_value);
        return;
    }
    if matches!(
        operation,
        "clonePacketBinaryEncode" | "clonePacketBufferEncode" | "clonePacketBinaryDecode"
    ) {
        super::worker_packets::dispatch(scope, operation, arguments, return_value);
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
    if matches!(
        operation,
        "bindNodeWrapper"
            | "nodeHandle"
            | "nodeWrapper"
            | "bindAttributeWrapper"
            | "attributeComparisonData"
    ) {
        super::node_wrappers::dispatch(scope, operation, arguments, return_value);
        return;
    }
    if operation == "controlValidation" {
        super::control_validation::dispatch(scope, arguments, return_value);
        return;
    }
    if matches!(
        operation,
        "frameWindow" | "frameDocument" | "discardFrame" | "frameActive" | "objectResourceChanged"
    ) {
        super::frames::dispatch(scope, operation, arguments, return_value);
        return;
    }
    if operation == "queueMicrotask" {
        // HTML microtasks share V8's job queue, not the author's replaceable Promise API.
        // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#microtask-queuing
        match v8::Local::<v8::Function>::try_from(arguments.get(1)) {
            Ok(callback) => scope.enqueue_microtask(callback),
            Err(_) => throw_error(
                scope,
                JsError {
                    kind: JsErrorKind::Type,
                    message: "queueMicrotask requires a callback".into(),
                },
            ),
        }
        return;
    }
    if operation == "compileEventHandler" {
        super::event_handlers::compile(scope, arguments, return_value);
        return;
    }
    if operation == "runParserScript" {
        super::parser_scripts::run(scope, arguments, return_value);
        return;
    }
    if operation == "runWorkerScript" {
        super::parser_scripts::run_imported(scope, arguments);
        return;
    }
    if operation == "parserMicrotaskCheckpoint" {
        // Parser continuations invoke author callbacks from the bootstrap's private
        // plumbing, not an author script. No HostState borrow may span these jobs.
        scope.perform_microtask_checkpoint();
        return;
    }
    // Check lengths before copying untrusted strings into native allocations.
    if matches!(operation, "storageGet" | "storageSet" | "storageRemove") {
        let units: usize = (2..arguments.length())
            .filter_map(|index| v8::Local::<v8::String>::try_from(arguments.get(index)).ok())
            .map(|value| value.length())
            .sum();
        if units > crate::limits::MAX_STORAGE_BYTES_PER_ORIGIN {
            return_value.set(match operation {
                "storageSet" => v8::Boolean::new(scope, false).into(),
                "storageGet" => v8::null(scope).into(),
                _ => v8::undefined(scope).into(),
            });
            return;
        }
    }
    if matches!(
        operation,
        "arrayBufferDetach"
            | "arrayBufferLock"
            | "cloneBinaryEncode"
            | "cloneBinaryDecode"
            | "cloneBinaryView"
            | "cloneBufferEncode"
    ) {
        super::binary_clone::dispatch(scope, operation, arguments, return_value);
        return;
    }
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
    let mut values = Vec::with_capacity(arguments.length().max(1) as usize);
    values.push(JsValue::Undefined);
    for index in 1..arguments.length() {
        let value =
            if index >= 2 && matches!(operation, "storageGet" | "storageSet" | "storageRemove") {
                storage_value_from_v8(scope, arguments.get(index))
            } else {
                value_from_v8(scope, arguments.get(index))
            };
        match value {
            Ok(value) => values.push(value),
            Err(error) => {
                throw_error(scope, error);
                return;
            }
        }
    }
    let routed = (operation == "intersectionGeometry")
        .then(|| super::frames::intersection_geometry(scope, &values))
        .flatten();
    let policy_updates_before = matches!(
        operation,
        "appendChild" | "insertBefore" | "innerHtmlSet" | "innerHtmlAppend"
    )
    .then(|| bridge.policy_update_count())
    .flatten();
    let result = routed
        .map_or_else(|| bridge.dispatch_owned(operation, &mut values), Ok)
        .and_then(|value| values::value_to_v8_owned(scope, value));
    // A dynamically inserted meta CSP takes effect before appendChild/insertBefore (or an
    // HTML-fragment setter) returns to author code. V8's string-code-generation gate must
    // follow that policy in this same task, not merely at the next parser checkpoint.
    if policy_updates_before.is_some_and(|before| {
        bridge
            .policy_update_count()
            .is_some_and(|after| after > before)
    }) && let Some(allowed) = bridge.code_generation_allowed()
    {
        scope
            .get_current_context()
            .set_allow_generation_from_strings(allowed);
    }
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
