//! Canvas bitmap mutations request a rendering opportunity without changing DOM geometry.

use super::*;

pub(super) fn dispatch(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> Option<JsValue> {
    if operation == "canvasSharesFrames" {
        return Some(JsValue::Boolean(state.gpu_canvas_enabled));
    }
    if operation == "canvasWebGlPaintSnapshot" {
        #[cfg(windows)]
        {
            let owner = state
                .node(argument_id(args, 2))
                .filter(|node| node.tag_name() == Some("canvas") && state.is_connected(node));
            if owner.is_none() {
                return Some(JsValue::Null);
            }
            if !state.canvas_presentations.available() {
                if !state.canvas_presentations.active() {
                    return Some(JsValue::Null);
                }
                state.defer_canvas_poll();
                return Some(JsValue::String("[0,0,0,1,true,false]".into()));
            }
            let gpu_eligible = state.gpu_canvas_enabled
                && args
                    .get(3)
                    .is_some_and(|value| value.as_boolean() == Some(true));
            let export = if gpu_eligible {
                let dirty = args.get(5).and_then(JsValue::as_boolean) != Some(false);
                match state.webgl.gpu_frame(argument_id(args, 1), dirty) {
                    Ok(export) => Some(export),
                    Err(error) => {
                        state.diagnose(format!(
                            "GPU Canvas export declined; using CPU presentation: {error}"
                        ));
                        None
                    }
                }
            } else {
                None
            };
            if gpu_eligible
                && let Some(owner) = owner.as_ref()
                && let Some(export) = export
                && export.supported
            {
                let finished = export.frame.is_some();
                let record = export
                    .frame
                    .and_then(|frame| state.canvas_presentations.record_gpu(owner.id(), frame));
                let pending = export.pending || (finished && record.is_none());
                if pending {
                    state.defer_canvas_poll();
                }
                let (width, height, token) = record.unwrap_or((0, 0, 0));
                return Some(JsValue::String(format!(
                    "[{width},{height},{token},1,{pending},{}]",
                    export.submitted
                )));
            }
            let fallback = args
                .get(4)
                .is_some_and(|value| value.as_boolean() == Some(true))
                || gpu_eligible;
            let bitmap = if fallback {
                match state.webgl.paint_fallback(argument_id(args, 1)) {
                    Ok(bitmap) => bitmap,
                    Err(error) => {
                        state.diagnose(format!(
                            "GPU Canvas repair unavailable; using the drawing buffer: {error}"
                        ));
                        return Some(JsValue::Null);
                    }
                }
            } else {
                state.webgl.canvas_snapshot(argument_id(args, 1))
            };
            if fallback && bitmap.is_none() {
                return Some(JsValue::String("[0,0,0]".into()));
            }
            if let Some(owner) = owner
                && state.canvas_presentations.available()
                && let Some(bitmap) = bitmap
                && let Some((width, height, token)) =
                    state.canvas_presentations.record(owner.id(), bitmap)
            {
                // Scalar wire metadata also avoids invoking inherited Array
                // setters while the V8 bridge constructs a private reply.
                return Some(JsValue::String(format!("[{width},{height},{token}]")));
            }
        }
        return Some(JsValue::Null);
    }
    if operation == "canvasWebGpuPaintSnapshot" {
        #[cfg(windows)]
        return Some(webgpu_paint_snapshot(args, state));
        #[cfg(not(windows))]
        return Some(JsValue::Null);
    }
    if operation != "canvasPaintDirty" {
        return None;
    }
    let connected = state
        .node(argument_id(args, 1))
        .is_some_and(|node| node.tag_name() == Some("canvas") && state.is_connected(&node));
    if connected {
        state.timers.request_surface_repaint();
    }
    Some(JsValue::Boolean(connected))
}

/// `[width, height, token, gpu, pending, submitted]` for the paint hook, like
/// the WebGL operation above. The owner presents WebGPU frames asynchronously,
/// so a frame in flight is `pending` and the last displayed one stays visible.
#[cfg(windows)]
fn webgpu_paint_snapshot(args: &[JsValue], state: &mut HostState) -> JsValue {
    let canvas = u64::from(argument_id(args, 1));
    let owner = state
        .node(argument_id(args, 2))
        .filter(|node| node.tag_name() == Some("canvas") && state.is_connected(node));
    let Some(owner) = owner else {
        return JsValue::Null;
    };
    if !state.canvas_presentations.available() {
        if !state.canvas_presentations.active() {
            return JsValue::Null;
        }
        state.defer_canvas_poll();
        return JsValue::String("[0,0,0,1,true,false]".into());
    }
    let repair = args.get(3).and_then(JsValue::as_boolean) == Some(true);
    if state.gpu_canvas_enabled && !repair {
        let export = state.webgpu.frame(canvas);
        let frame = export.frame.filter(|frame| {
            [(frame.width, args.get(4)), (frame.height, args.get(5))]
                .into_iter()
                .all(|(size, wanted)| {
                    wanted
                        .and_then(JsValue::as_number)
                        .is_none_or(|wanted| wanted == f64::from(size))
                })
        });
        // A frame from before a resize is no answer. With nothing newer under way, read pixels.
        let outdated = export.frame.is_some() && frame.is_none();
        if export.supported && (!outdated || export.pending) {
            let record =
                frame.and_then(|frame| state.canvas_presentations.record_gpu(owner.id(), frame));
            let pending = export.pending;
            if pending {
                state.defer_canvas_poll();
            }
            let (width, height, token) = record.unwrap_or((0, 0, 0));
            return JsValue::String(format!("[{width},{height},{token},1,{pending},true]"));
        }
    }
    let bitmap = state
        .webgpu
        .snapshot(canvas)
        .map(|snapshot| (snapshot.width, snapshot.height, snapshot.pixels));
    bitmap
        .and_then(|bitmap| state.canvas_presentations.record(owner.id(), bitmap))
        .map_or(JsValue::Null, |(width, height, token)| {
            JsValue::String(format!("[{width},{height},{token}]"))
        })
}
