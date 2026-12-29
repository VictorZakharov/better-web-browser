//! Operations that work on JavaScript values or the realm itself, so the bridge neither
//! converts their arguments nor routes them to the document or worker host.
use super::super::{
    binary_clone, control_validation, event_handlers, frames, node_wrappers, parser_scripts,
    trusted_types, worker_packets,
};
use super::*;

/// Answers a call by itself. The arguments still are JavaScript values.
type RealmAnswer = fn(&mut v8::PinScope, &str, v8::FunctionCallbackArguments, v8::ReturnValue);

pub(super) fn find(operation: &str) -> Option<RealmAnswer> {
    canvas_answer(operation)
        .or_else(|| realm_answer(operation))
        .or_else(|| buffer_or_job_answer(operation))
}

fn canvas_answer(operation: &str) -> Option<RealmAnswer> {
    let answer: RealmAnswer = match operation {
        "canvasPaintPaths"
        | "canvasPaintLater"
        | "canvasDrawImage"
        | "canvasSettle"
        | "canvasArcPointsDirect" => canvas_direct::dispatch,
        "canvasDecodeStart" | "canvasDecodeTake" => image_decode::dispatch,
        "nodeChangeCounts" => |scope, _, _, output| change_count::dispatch(scope, output),
        "canvasBitmapHasHiddenRgb" => {
            |scope, _, arguments, output| canvas_inspect::dispatch(scope, arguments, output)
        }
        #[cfg(windows)]
        "webglCommandPacket" => {
            |scope, _, arguments, output| gpu_packet::dispatch(scope, arguments, output)
        }
        #[cfg(windows)]
        "webglCommandValues" => {
            |scope, _, arguments, output| gpu_numeric::dispatch(scope, arguments, output)
        }
        _ => return None,
    };
    Some(answer)
}

/// Operations on the realm's wrappers, frames, messages and scripts.
fn realm_answer(operation: &str) -> Option<RealmAnswer> {
    let answer: RealmAnswer = match operation {
        "workerPostMessageValue" | "workerPostValue" => worker::dispatch,
        "clonePacketBinaryEncode" | "clonePacketBufferEncode" | "clonePacketBinaryDecode" => {
            worker_packets::dispatch
        }
        "bindNodeWrapper"
        | "nodeHandle"
        | "nodeWrapper"
        | "bindAttributeWrapper"
        | "attributeComparisonData" => node_wrappers::dispatch,
        "controlValidation" => {
            |scope, _, arguments, output| control_validation::dispatch(scope, arguments, output)
        }
        "frameWindow"
        | "frameDocument"
        | "discardFrame"
        | "frameActive"
        | "objectResourceChanged" => frames::dispatch,
        "compileEventHandler" => {
            |scope, _, arguments, output| event_handlers::compile(scope, arguments, output)
        }
        "runParserScript" => {
            |scope, _, arguments, output| parser_scripts::run(scope, arguments, output)
        }
        "trustedValueBrand" | "trustedValueText" | "trustedEvalHook" => trusted_types::dispatch,
        "runWorkerScript" => {
            |scope, _, arguments, _| parser_scripts::run_imported(scope, arguments)
        }
        _ => return None,
    };
    Some(answer)
}

fn buffer_or_job_answer(operation: &str) -> Option<RealmAnswer> {
    let answer: RealmAnswer = match operation {
        "queueMicrotask" => |scope, _, arguments, _| queue_microtask(scope, &arguments),
        // Parser continuations invoke author callbacks from the bootstrap's private
        // plumbing, not an author script. No HostState borrow may span these jobs.
        "parserMicrotaskCheckpoint" => |scope, _, _, _| scope.perform_microtask_checkpoint(),
        "arrayBufferDetach" | "arrayBufferLock" | "cloneBinaryEncode" | "cloneBinaryDecode"
        | "cloneBinaryView" | "cloneBufferEncode" => binary_clone::dispatch,
        _ => return None,
    };
    Some(answer)
}

/// HTML microtasks share V8's job queue, not the author's replaceable Promise API.
/// https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#microtask-queuing
fn queue_microtask(scope: &mut v8::PinScope, arguments: &v8::FunctionCallbackArguments) {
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
}
