//! Bounded paint snapshots from the private Canvas hook at rendering checkpoints.

use super::*;
use crate::engine::script::host_state::canvas_presentation::Batch;
use crate::limits::{MAX_CANVAS_PIXELS, MAX_PRESENTED_CANVASES};

pub(crate) struct CanvasPaintSnapshot {
    pub(crate) node: NodeId,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) content_size: (u32, u32),
    pub(crate) pixels: Option<Vec<u8>>,
    pub(crate) gpu_frame: Option<crate::gpu_frame::GpuFrame>,
}

fn unsigned(value: &JsValue) -> Option<u32> {
    let number = value.as_number()?;
    (number.is_finite() && number >= 0.0 && number <= f64::from(u32::MAX) && number.fract() == 0.0)
        .then_some(number as u32)
}

/// The bitmaps of one capture that stay outside script, and the bytes read so far.
struct Transfers {
    native: Batch,
    total_bytes: usize,
}

impl Transfers {
    /// The GPU frame or bitmap behind a record's last field.
    fn take(
        &mut self,
        pixels: JsValue,
        node: NodeId,
        width: u32,
        height: u32,
    ) -> Result<(Option<Vec<u8>>, Option<crate::gpu_frame::GpuFrame>), String> {
        let pixels = match pixels {
            JsValue::Null => return Ok((None, None)),
            JsValue::Bytes(pixels) => pixels,
            JsValue::Number(_) => {
                let token =
                    unsigned(&pixels).ok_or("Canvas snapshot has an invalid transfer token")?;
                let frame = self.native.take_gpu(token, node, width, height);
                if frame.is_some() {
                    return Ok((None, frame));
                }
                self.native
                    .take(token, node, width, height)
                    .ok_or("Canvas snapshot has no matching native transfer")?
            }
            _ => return Err("Canvas snapshot pixels have an invalid type".into()),
        };
        self.count(&pixels, width, height)?;
        Ok((Some(pixels), None))
    }

    fn count(&mut self, pixels: &[u8], width: u32, height: u32) -> Result<(), String> {
        let count = (width as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| "Canvas bitmap dimensions overflow".to_string())?;
        if count == 0 || count > MAX_CANVAS_PIXELS || pixels.len() != count * 4 {
            return Err("Canvas snapshot exceeds its pixel limit".into());
        }
        self.total_bytes = self
            .total_bytes
            .checked_add(pixels.len())
            .ok_or_else(|| "Canvas snapshot byte count overflow".to_string())?;
        if self.total_bytes > crate::limits::MAX_PAGE_DECODED_IMAGE_BYTES {
            return Err("Canvas snapshots exceed the page image budget".into());
        }
        Ok(())
    }
}

fn read_snapshot(
    record: JsValue,
    host: &RefCell<HostState>,
    transfers: &mut Transfers,
) -> Result<CanvasPaintSnapshot, String> {
    let JsValue::Array(fields) = record else {
        return Err("Canvas snapshot record is not an array".into());
    };
    let [handle, width, height, content_width, content_height, pixels]: [JsValue; 6] = fields
        .try_into()
        .map_err(|_| "Canvas snapshot record has the wrong shape")?;
    let (Some(handle), Some(width), Some(height)) =
        (unsigned(&handle), unsigned(&width), unsigned(&height))
    else {
        return Err("Canvas snapshot has invalid dimensions or node handle".into());
    };
    let content_size = unsigned(&content_width)
        .zip(unsigned(&content_height))
        .ok_or("Canvas snapshot has invalid content dimensions")?;
    let node = host
        .borrow()
        .node(handle)
        .filter(|node| node.tag_name() == Some("canvas"))
        .ok_or_else(|| "Canvas snapshot has no matching element".to_string())?;
    let (pixels, gpu_frame) = transfers.take(pixels, node.id(), width, height)?;
    Ok(CanvasPaintSnapshot {
        node: node.id(),
        width,
        height,
        content_size,
        pixels,
        gpu_frame,
    })
}

impl ScriptRuntime {
    pub(crate) fn set_gpu_canvas_enabled(&mut self, enabled: bool) {
        let mut host = self.host.borrow_mut();
        host.gpu_canvas_enabled = enabled;
        host.gpu_canvas_fallback = !enabled;
        if !enabled {
            host.timers.request_surface_repaint();
        }
    }
    pub(crate) fn take_canvas_presentation(&mut self) -> Result<Vec<CanvasPaintSnapshot>, String> {
        if !self.initialized {
            return Ok(Vec::new());
        }
        let Some(context) = self.context.as_deref_mut() else {
            return Ok(Vec::new());
        };
        if !self.host.borrow_mut().canvas_presentations.begin() {
            return Err("Canvas snapshot capture is already active".into());
        }
        self.host.borrow_mut().canvas_poll.clear();
        let fallback = self.host.borrow().gpu_canvas_fallback;
        let response =
            context.call_global("__takeCanvasPresentation", &[JsValue::Boolean(fallback)]);
        // Always retire the transfer batch, including a hook exception or a
        // malformed reply. Unreferenced native pixels drop with this local batch.
        let native = self.host.borrow_mut().canvas_presentations.finish();
        let response = response.map_err(|error| format!("snapshot Canvas pixels: {error}"))?;
        let JsValue::Array(records) = response else {
            return Err("Canvas snapshot hook returned an invalid batch".into());
        };
        if records.len() > MAX_PRESENTED_CANVASES {
            return Err("Canvas snapshot batch exceeds the surface limit".into());
        }
        let mut transfers = Transfers {
            native,
            total_bytes: 0,
        };
        records
            .into_iter()
            .map(|record| read_snapshot(record, &self.host, &mut transfers))
            .collect()
    }
}
