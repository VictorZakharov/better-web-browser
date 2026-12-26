//! Atomic preflight of owned multi-draw lists before one genuine ANGLE call.
//! Native pointer lists contain only checked element-buffer byte offsets.
use super::{Command, MAX_DRAW_VERTICES, Result, WebGl, buffers::checked_mode, gl};
use serde_json::Value;
use std::ffi::c_void;

mod native_calls;
#[cfg(test)]
mod tests;

pub(super) const MAX_DRAWS: usize = 4096;

struct Batch {
    mode: u32,
    kind: u32,
    indexed: bool,
    instanced: bool,
    starts: Vec<i32>,
    counts: Vec<i32>,
    instances: Vec<i32>,
    work: u64,
}

impl Batch {
    fn parse(c: &Command) -> Result<Self> {
        let mode = checked_mode(c.u(0)?)?;
        let kind = c.u(1)?;
        let draws = c.u(2)? as usize;
        if draws > MAX_DRAWS {
            return Err(gl::OUT_OF_MEMORY);
        }
        if c.i.len() != 3 + draws * 3 || !c.f.is_empty() || !c.text.is_empty() {
            return Err(gl::INVALID_VALUE);
        }
        let (indexed, instanced) = match c.op.as_str() {
            "multiDrawElementsWEBGL" => (true, false),
            "multiDrawElementsInstancedWEBGL" => (true, true),
            "multiDrawArraysInstancedWEBGL" => (false, true),
            _ => (false, false),
        };
        let mut batch = Self {
            mode,
            kind,
            indexed,
            instanced,
            starts: Vec::with_capacity(draws),
            counts: Vec::with_capacity(draws),
            instances: Vec::with_capacity(draws),
            work: 0,
        };
        for index in 0..draws {
            batch.push(c.signed(3 + index * 3)?)?;
        }
        if batch.work > u64::from(MAX_DRAW_VERTICES)
            || batch
                .counts
                .iter()
                .chain(&batch.instances)
                .any(|v| *v as u32 > MAX_DRAW_VERTICES)
        {
            return Err(gl::INVALID_VALUE);
        }
        Ok(batch)
    }

    fn push(&mut self, [start, count, instances]: [i32; 3]) -> Result<()> {
        if start < 0 || count < 0 || instances < 0 || (!self.instanced && instances != 1) {
            return Err(gl::INVALID_VALUE);
        }
        if !self.indexed && i64::from(start) + i64::from(count) > i64::from(i32::MAX) + 1 {
            return Err(gl::INVALID_VALUE);
        }
        self.work = self
            .work
            .checked_add(count as u64 * instances as u64)
            .ok_or(gl::INVALID_VALUE)?;
        self.starts.push(start);
        self.counts.push(count);
        self.instances.push(instances);
        Ok(())
    }

    /// Issue the whole batch as one driver call.
    fn submit(&self, entries: super::multi_draw_entries::Entries) {
        let draws = self.counts.len() as i32;
        let (mode, kind) = (self.mode, self.kind);
        let (starts, counts) = (self.starts.as_ptr(), self.counts.as_ptr());
        let instances = self.instances.as_ptr();
        if !self.indexed {
            // SAFETY: owned, bounded, prevalidated lists, with the exact pinned ABI.
            unsafe {
                if self.instanced {
                    (entries.arrays_instanced)(mode, starts, counts, instances, draws);
                } else {
                    (entries.arrays)(mode, starts, counts, draws);
                }
            }
            return;
        }
        let offsets = self
            .starts
            .iter()
            .map(|offset| *offset as usize as *const c_void)
            .collect::<Vec<_>>();
        // SAFETY: owned lists remain alive across the synchronous call;
        // each offset/range is checked against the bound element buffer.
        unsafe {
            if self.instanced {
                (entries.elements_instanced)(
                    mode,
                    counts,
                    kind,
                    offsets.as_ptr(),
                    instances,
                    draws,
                );
            } else {
                (entries.elements)(mode, counts, kind, offsets.as_ptr(), draws);
            }
        }
    }
}

impl WebGl {
    pub(super) fn multi_draw_command(&mut self, c: &Command) -> Result<Value> {
        if !self.extensions.multi_draw {
            return Err(gl::INVALID_OPERATION);
        }
        let batch = Batch::parse(c)?;
        let size = if batch.indexed {
            self.index_size(batch.kind)?
        } else {
            0
        };
        self.validate_program()?;
        self.validate_framebuffer()?;
        let captured = self.prepare_transform_capture(
            batch.mode,
            batch.indexed,
            batch
                .counts
                .iter()
                .zip(&batch.instances)
                .map(|(count, instances)| (*count as u32, *instances as u32)),
        )?;
        // Validate the entire batch, including late invalid draws, before any
        // driver call can change framebuffer/feedback state.
        if let Some((vertex, instances)) = self.batch_maxima(&batch, size)? {
            self.validate_instance_attributes(vertex, instances, batch.instanced)?;
        }
        let entries = self
            .extensions
            .multi_draw_entries
            .ok_or(gl::INVALID_OPERATION)?;
        let _sampling = self.sampling_guard()?;
        batch.submit(entries);
        self.driver_result()?;
        self.record_transform_capture(captured);
        Ok(Value::Null)
    }

    /// The highest vertex index and instance count of the draws that read any.
    /// Vertex and divisor attributes have independent maxima. Combining
    /// them avoids repeated reflection/allocations for each subdraw without
    /// accepting a range that any individual draw would access out of bounds.
    fn batch_maxima(&mut self, batch: &Batch, size: usize) -> Result<Option<(u32, u32)>> {
        let mut maxima = None;
        for index in 0..batch.counts.len() {
            if let Some(maximum) = self.draw_maximum(batch, index, size)? {
                let (vertex, instances): (u32, u32) = maxima.unwrap_or_default();
                maxima = Some((
                    vertex.max(maximum),
                    instances.max(batch.instances[index] as u32),
                ));
            }
        }
        Ok(maxima)
    }

    /// Zero-work draws keep their slot, preserving gl_DrawID for all following draws.
    fn draw_maximum(&mut self, batch: &Batch, index: usize, size: usize) -> Result<Option<u32>> {
        let start = batch.starts[index] as usize;
        let count = batch.counts[index] as u32;
        if batch.indexed && !start.is_multiple_of(size) {
            return Err(gl::INVALID_OPERATION);
        }
        if count == 0 || batch.instances[index] == 0 {
            return Ok(None);
        }
        if batch.indexed {
            return self.maximum_index(count as usize, size, start);
        }
        (start as u32)
            .checked_add(count - 1)
            .map(Some)
            .ok_or(gl::INVALID_VALUE)
    }
}
