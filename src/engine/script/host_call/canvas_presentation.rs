//! Canvas bitmap mutations request a rendering opportunity without changing DOM geometry.

use super::*;

pub(super) fn dispatch(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> Option<JsValue> {
    match operation {
        "canvasSharesFrames" => Some(JsValue::Boolean(state.gpu_canvas_enabled)),
        #[cfg(windows)]
        "canvasWebGlPaintSnapshot" => Some(webgl_paint_snapshot(args, state)),
        #[cfg(windows)]
        "canvasWebGpuPaintSnapshot" => Some(webgpu_paint_snapshot(args, state)),
        #[cfg(not(windows))]
        "canvasWebGlPaintSnapshot" | "canvasWebGpuPaintSnapshot" => Some(JsValue::Null),
        "canvasPaintDirty" => {
            let connected = connected_canvas(state, argument_id(args, 1)).is_some();
            if connected {
                state.timers.request_surface_repaint();
            }
            Some(JsValue::Boolean(connected))
        }
        _ => None,
    }
}

fn connected_canvas(state: &HostState, id: u32) -> Option<NodeRef> {
    state
        .node(id)
        .filter(|node| node.tag_name() == Some("canvas") && state.is_connected(node))
}

/// The reply while no presentation slot is free, or `None` when one is.
#[cfg(windows)]
fn busy_reply(state: &mut HostState) -> Option<JsValue> {
    if state.canvas_presentations.available() {
        return None;
    }
    if !state.canvas_presentations.active() {
        return Some(JsValue::Null);
    }
    state.defer_canvas_poll();
    Some(JsValue::String("[0,0,0,1,true,false]".into()))
}

#[cfg(windows)]
fn webgl_paint_snapshot(args: &[JsValue], state: &mut HostState) -> JsValue {
    let Some(owner) = connected_canvas(state, argument_id(args, 2)) else {
        return JsValue::Null;
    };
    if let Some(reply) = busy_reply(state) {
        return reply;
    }
    let is_true = |index: usize| args.get(index).and_then(JsValue::as_boolean) == Some(true);
    let gpu_eligible = state.gpu_canvas_enabled && is_true(3);
    if gpu_eligible && let Some(reply) = webgl_gpu_frame(args, state, &owner) {
        return reply;
    }
    let fallback = is_true(4) || gpu_eligible;
    webgl_bitmap(argument_id(args, 1), fallback, state, &owner)
}

/// Presents the frame on the GPU, or returns `None` when its context cannot export it.
#[cfg(windows)]
fn webgl_gpu_frame(args: &[JsValue], state: &mut HostState, owner: &NodeRef) -> Option<JsValue> {
    let dirty = args.get(5).and_then(JsValue::as_boolean) != Some(false);
    let export = match state.webgl.gpu_frame(argument_id(args, 1), dirty) {
        Ok(export) => export,
        Err(error) => {
            state.diagnose(format!(
                "GPU Canvas export declined; using CPU presentation: {error}"
            ));
            return None;
        }
    };
    if !export.supported {
        return None;
    }
    let finished = export.frame.is_some();
    let record = export
        .frame
        .and_then(|frame| state.canvas_presentations.record_gpu(owner.id(), frame));
    let pending = export.pending || (finished && record.is_none());
    if pending {
        state.defer_canvas_poll();
    }
    let (width, height, token) = record.unwrap_or((0, 0, 0));
    Some(JsValue::String(format!(
        "[{width},{height},{token},1,{pending},{}]",
        export.submitted
    )))
}

/// Presents pixels read back from the context, repaired for presentation when `fallback` is set.
#[cfg(windows)]
fn webgl_bitmap(id: u32, fallback: bool, state: &mut HostState, owner: &NodeRef) -> JsValue {
    let bitmap = if fallback {
        match state.webgl.paint_fallback(id) {
            Ok(bitmap) => bitmap,
            Err(error) => {
                state.diagnose(format!(
                    "GPU Canvas repair unavailable; using the drawing buffer: {error}"
                ));
                return JsValue::Null;
            }
        }
    } else {
        state.webgl.canvas_snapshot(id)
    };
    if fallback && bitmap.is_none() {
        return JsValue::String("[0,0,0]".into());
    }
    if state.canvas_presentations.available()
        && let Some(bitmap) = bitmap
        && let Some((width, height, token)) = state.canvas_presentations.record(owner.id(), bitmap)
    {
        // Scalar wire metadata also avoids invoking inherited Array
        // setters while the V8 bridge constructs a private reply.
        return JsValue::String(format!("[{width},{height},{token}]"));
    }
    JsValue::Null
}

/// `[width, height, token, gpu, pending, submitted]` for the paint hook, like
/// the WebGL operation above. The owner presents WebGPU frames asynchronously,
/// so a frame in flight is `pending` and the last displayed one stays visible.
#[cfg(windows)]
fn webgpu_paint_snapshot(args: &[JsValue], state: &mut HostState) -> JsValue {
    let canvas = u64::from(argument_id(args, 1));
    let Some(owner) = connected_canvas(state, argument_id(args, 2)) else {
        return JsValue::Null;
    };
    if let Some(reply) = busy_reply(state) {
        return reply;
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
