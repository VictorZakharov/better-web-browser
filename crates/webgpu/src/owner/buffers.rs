//! Buffer creation and mapping. JavaScript owns the author-visible mapped
//! memory; this side only copies whole ranges in and out of native mappings.
use super::device::Completed;
use super::objects::Object;
use super::{Handled, Owner};
use crate::ledger;
use crate::protocol::{Id, label};
use std::sync::Arc;
use wgpu_core::resource::Buffer;
use wgpu_types as wgt;

impl Owner {
    pub(super) fn create_buffer(
        &mut self,
        device: Id,
        id: Id,
        name: &str,
        size: u64,
        usage: u32,
        mapped: bool,
    ) -> Handled {
        let device = self.objects.device(device)?;
        let desc = wgt::BufferDescriptor {
            label: label(name),
            size,
            usage: wgt::BufferUsages::from_bits_retain(wgt::BufferUsagesBits([usage, 0])),
            mapped_at_creation: mapped,
        };
        let limit = device.native.limits().max_buffer_size;
        let buffer = if wgt::BufferUsages::from_bits(wgt::BufferUsagesBits([usage, 0])).is_none() {
            device.validation_error(format!("invalid buffer usage {usage:#x}"));
            Buffer::invalid(device.native.clone(), &desc)
        } else if size <= limit && !ledger::admits(size) {
            device.out_of_memory("GPU buffer exceeds this renderer's memory budget");
            Buffer::invalid(device.native.clone(), &desc)
        } else {
            let buffer = device.native.create_buffer(&desc);
            if size <= limit {
                ledger::charge_buffer(&buffer, size);
            }
            buffer
        };
        self.objects.insert(id, Object::Buffer(buffer));
        Ok(())
    }

    pub(super) fn map_buffer(
        &mut self,
        device: Id,
        id: Id,
        request: u64,
        mode: u32,
        offset: u64,
        size: Option<u64>,
    ) -> Handled {
        let device = self.objects.device(device)?;
        let buffer = self.objects.buffer(id)?;
        let mode = match mode {
            1 => wgt::MapMode::Read,
            2 => wgt::MapMode::Write,
            _ => {
                let message = "mapAsync requires exactly one of READ and WRITE";
                device.validation_error(message.into());
                self.events.reject(request, "OperationError", message);
                return Ok(());
            }
        };
        let size = size.unwrap_or_else(|| buffer.size().saturating_sub(offset));
        let read = mode == wgt::MapMode::Read;
        let completed = device.expect_callback();
        let target = buffer.clone();
        buffer.map_async(
            mode,
            offset,
            Some(size),
            Some(Box::new(move |result| {
                completed
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .push(Completed::Mapped {
                        request,
                        buffer: read.then_some(target),
                        offset,
                        size,
                        result: result.map(drop).map_err(|error| error.to_string()),
                    });
            })),
        );
        self.poll(&device);
        Ok(())
    }

    pub(super) fn write_mapped(
        &mut self,
        id: Id,
        ranges: &[(u64, u64)],
        mut bytes: &[u8],
    ) -> Handled {
        let buffer = self.objects.buffer(id)?;
        for &(offset, size) in ranges {
            let length = usize::try_from(size).map_err(|error| error.to_string())?;
            let (source, rest) = bytes
                .split_at_checked(length)
                .ok_or("mapped ranges exceed their data")?;
            bytes = rest;
            // An invalid, destroyed or lost buffer discards the author's writes.
            let Ok(mapping) = buffer.get_mapped_range(offset, Some(size)) else {
                continue;
            };
            let length = length.min(mapping.len() as usize);
            // SAFETY: the guard keeps this exact range mapped, native mappings
            // never overlap the decoded message, and nothing else writes to it.
            unsafe {
                std::ptr::copy_nonoverlapping(source.as_ptr(), mapping.ptr().as_ptr(), length);
            }
        }
        Ok(())
    }

    pub(super) fn destroy(&mut self, id: Id) -> Handled {
        match self.objects.get(id) {
            Some(Object::Buffer(buffer)) => {
                buffer.destroy();
                ledger::release_buffer(buffer);
            }
            Some(Object::Texture(texture, _)) => {
                texture.destroy();
                ledger::release_texture(texture);
            }
            Some(Object::QuerySet(query_set)) => query_set.destroy(),
            Some(Object::ExternalTexture(external, plane)) => {
                external.destroy();
                plane.destroy();
                ledger::release_texture(plane);
            }
            _ => return Err(format!("WebGPU object {id} cannot be destroyed")),
        }
        self.objects.mark_destroyed(id);
        Ok(())
    }
}

/// Copy a completed read mapping.
pub(super) fn read_mapped(buffer: &Arc<Buffer>, offset: u64, size: u64) -> Result<Vec<u8>, String> {
    let mapping = buffer
        .get_mapped_range(offset, Some(size))
        .map_err(|error| error.to_string())?;
    let length = usize::try_from(mapping.len()).map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|error| error.to_string())?;
    // SAFETY: the guard keeps `length` bytes mapped while they are copied, and
    // the GPU cannot access a mapped buffer.
    unsafe {
        std::ptr::copy_nonoverlapping(mapping.ptr().as_ptr(), bytes.as_mut_ptr(), length);
        bytes.set_len(length);
    }
    Ok(bytes)
}
