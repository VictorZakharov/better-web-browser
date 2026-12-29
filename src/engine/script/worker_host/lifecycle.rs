//! Loading, completion and closing of a worker's scripts.
use super::*;

#[derive(Serialize)]
struct ImportedScript {
    url: String,
    code: String,
}

pub(super) fn dispatch(
    operation: &str,
    args: &[JsValue],
    state: &mut WorkerHostState,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "workerModuleComplete" => complete_module(args, state)?,
        "workerImportScripts" => import_scripts(args, state)?,
        "workerClose" => {
            close(state);
            JsValue::undefined()
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}

fn complete_module(args: &[JsValue], state: &mut WorkerHostState) -> JsResult<JsValue> {
    let succeeded = args.get(2).and_then(JsValue::as_boolean).unwrap_or(false);
    let reason = argument_string(args, 3)?;
    state.module_evaluation_completion = Some(if succeeded {
        Ok(())
    } else {
        Err(if reason.is_empty() {
            "Worker module evaluation rejected".into()
        } else {
            reason
        })
    });
    Ok(JsValue::undefined())
}

fn close(state: &mut WorkerHostState) {
    state.closed = true;
    state.loaded_web_fonts.clear();
    #[cfg(windows)]
    {
        state.canvas_text = None;
    }
    state.image_frames.cancel_all();
    state.audio_codecs.cancel_all();
    state.webgl.clear();
    state.webgpu.clear();
    state.video_codecs.cancel_all();
}

/// What `importScripts` throws as a `DOMException`, which only its script side can make.
fn import_failure(name: &str, message: String) -> JsValue {
    js_string(serde_json::json!({ "name": name, "message": message }).to_string())
}

fn import_scripts(args: &[JsValue], state: &mut WorkerHostState) -> JsResult<JsValue> {
    if state.kind == ScriptKind::Module {
        return Err(JsNativeError::typ()
            .with_message("importScripts is unavailable in module workers")
            .into());
    }
    let urls: Vec<String> = serde_json::from_str(&argument_string(args, 1)?)
        .map_err(|error| JsNativeError::typ().with_message(error.to_string()))?;
    let mut scripts = Vec::new();
    for value in urls {
        let Some(url) = resolve_url(&state.source_url, &value) else {
            return Ok(import_failure(
                "SyntaxError",
                format!("invalid importScripts URL: {value}"),
            ));
        };
        let allowed = state
            .policy
            .check_request_with_script(
                crate::fetch::RequestDestination::Script,
                &url,
                0,
                Some(&crate::fetch::csp::ScriptSource {
                    nonce: None,
                    parser_inserted: false,
                }),
            )
            .map_err(|error| error.to_string());
        let code = match allowed.and_then(|()| (state.source_loader)(&url, ScriptKind::Classic)) {
            Ok(code) => code,
            Err(error) => return Ok(import_failure("NetworkError", error)),
        };
        if state.imported_script_bytes.saturating_add(code.len()) > MAX_SCRIPT_BYTES {
            return Err(JsNativeError::range()
                .with_message("importScripts exceeded the Worker JavaScript byte limit")
                .into());
        }
        state.imported_script_bytes += code.len();
        scripts.push(ImportedScript { url, code });
    }
    serde_json::to_string(&scripts)
        .map(js_string)
        .map_err(|error| {
            JsNativeError::error()
                .with_message(error.to_string())
                .into()
        })
}
