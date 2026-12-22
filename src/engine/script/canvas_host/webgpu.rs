//! Realm-owned WebGPU bridge. The bindings and the owner thread speak the
//! protocol of `breeze-webgpu`; this module only moves messages and pixels.
use super::super::binding_helpers::{argument_id, argument_string};
use super::super::*;

#[cfg(windows)]
pub(crate) use breeze_webgpu::WebGpu;
/// WebGPU needs Direct3D 12. Elsewhere the realm has no `navigator.gpu`.
#[cfg(not(windows))]
#[derive(Default)]
pub(crate) struct WebGpu;
#[cfg(not(windows))]
impl WebGpu {
    pub(crate) fn clear(&mut self) {}
}

/// Queue one message. Its bytes are already an independent copy of the author's
/// data, so an owned argument list hands them to the owner without another copy.
#[cfg(windows)]
pub(in crate::engine::script) fn post_owned(
    args: &mut [JsValue],
    gpu: &mut WebGpu,
) -> JsResult<JsValue> {
    let message = argument_string(args, 1)?;
    let bytes = super::owned_pixels::take(args, 2).unwrap_or_default();
    gpu.post(&message, bytes);
    Ok(JsValue::Undefined)
}

pub(crate) fn dispatch(
    operation: &str,
    args: &[JsValue],
    gpu: &mut WebGpu,
) -> JsResult<Option<JsValue>> {
    if !matches!(
        operation,
        "webGpuPost" | "webGpuDrain" | "webGpuSnapshot" | "webGpuPace"
    ) {
        return Ok(None);
    }
    #[cfg(not(windows))]
    {
        let _ = (args, gpu);
        Ok(Some(JsValue::Null))
    }
    #[cfg(windows)]
    Ok(Some(match operation {
        "webGpuPost" => {
            let bytes = args.get(2).and_then(JsValue::as_bytes);
            gpu.post(
                &argument_string(args, 1)?,
                bytes.map(<[u8]>::to_vec).unwrap_or_default(),
            );
            JsValue::Undefined
        }
        // Alternating event text and optional bytes, in completion order.
        "webGpuDrain" if gpu.has_events() => JsValue::Array(
            gpu.drain()
                .into_iter()
                .flat_map(|event| {
                    [
                        JsValue::String(event.json),
                        event.bytes.map_or(JsValue::Null, JsValue::Bytes),
                    ]
                })
                .collect(),
        ),
        "webGpuDrain" => JsValue::Null,
        "webGpuPace" => {
            gpu.pace(u64::from(argument_id(args, 1)));
            JsValue::Undefined
        }
        _ => gpu
            .snapshot(u64::from(argument_id(args, 1)))
            .map_or(JsValue::Null, |snapshot| {
                JsValue::Array(vec![
                    JsValue::from(snapshot.width),
                    JsValue::from(snapshot.height),
                    JsValue::Bytes(snapshot.pixels),
                ])
            }),
    }))
}
