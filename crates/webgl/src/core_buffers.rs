//! GLES3 buffer transfers use bounded offsets and owned native readback bytes.
//! https://registry.khronos.org/webgl/specs/latest/2.0/#3.7.3
use super::{ApiVersion, Command, Kind, MAX_UPLOAD_BYTES, Result, WebGl, gl, json};
use serde_json::Value;
use std::ops::Range;

pub(super) const COPY_READ: u32 = 0x8f36;
pub(super) const COPY_WRITE: u32 = 0x8f37;
pub(super) const UNIFORM: u32 = 0x8a11;
pub(super) const PIXEL_PACK: u32 = 0x88eb;
pub(super) const PIXEL_UNPACK: u32 = 0x88ec;
pub(super) const TRANSFORM_FEEDBACK: u32 = 0x8c8e;

pub(super) fn extra_target(target: u32) -> bool {
    [
        COPY_READ,
        COPY_WRITE,
        UNIFORM,
        PIXEL_PACK,
        PIXEL_UNPACK,
        TRANSFORM_FEEDBACK,
    ]
    .contains(&target)
}

pub(super) fn classification(target: u32) -> u32 {
    match target {
        COPY_READ | COPY_WRITE => 0,
        gl::ELEMENT_ARRAY_BUFFER => gl::ELEMENT_ARRAY_BUFFER,
        _ => gl::ARRAY_BUFFER,
    }
}

/// Two buffers by name, each with the bytes to read or write.
struct BufferCopy {
    targets: [u32; 2],
    source: (u32, Range<usize>),
    destination: (u32, Range<usize>),
}

impl WebGl {
    pub(super) fn core_buffer_parameter(&self, pname: u32) -> Result<Option<Value>> {
        let target = match pname {
            COPY_READ | COPY_WRITE => pname,
            0x8a28 => UNIFORM,
            0x88ed => PIXEL_PACK,
            0x88ef => PIXEL_UNPACK,
            0x8c8f => TRANSFORM_FEEDBACK,
            _ => return Ok(None),
        };
        if self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_ENUM);
        }
        let id = *self.core_buffer_bindings.get(&target).unwrap_or(&0);
        Ok(Some(super::objects::binding_value(id)))
    }

    pub(super) fn core_buffer_command(&mut self, command: &Command) -> Result<Value> {
        if self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_OPERATION);
        }
        match command.op.as_str() {
            "copyBufferSubData" => self.copy_buffer(command),
            "getBufferSubData" => self.read_buffer(command).map(|bytes| json!(bytes)),
            _ => Err(gl::INVALID_OPERATION),
        }
    }

    fn copy_buffer(&mut self, command: &Command) -> Result<Value> {
        let copy = self.buffer_copy(command)?;
        let (source, from) = &copy.source;
        let (destination, to) = &copy.destination;
        if source == destination && from.start < to.end && to.start < from.end {
            return Err(gl::INVALID_VALUE);
        }
        self.require_same_buffer_class(*source, *destination)?;
        let entries = self.core.as_ref().ok_or(gl::INVALID_OPERATION)?;
        // SAFETY: both native bindings are browser-owned, ranges are within
        // initialized storage, and all values fit the native pointer-size ABI.
        unsafe {
            (entries.copy_buffer)(
                copy.targets[0],
                copy.targets[1],
                from.start as isize,
                to.start as isize,
                from.len() as isize,
            );
        }
        self.driver_result()?;
        self.copy_buffer_mirror(copy.source, copy.destination)?;
        Ok(Value::Null)
    }

    fn buffer_copy(&self, command: &Command) -> Result<BufferCopy> {
        let targets @ [read, write] = command.unsigned(0)?;
        let source = self.bound_buffer(read)?;
        let destination = self.bound_buffer(write)?;
        self.validate_transform_buffer_use(read, source)?;
        self.validate_transform_buffer_use(write, destination)?;
        let [from, to, size] = nonnegative(command, 2)?;
        Ok(BufferCopy {
            targets,
            source: (source, self.buffer_range(source, from, size)?),
            destination: (destination, self.buffer_range(destination, to, size)?),
        })
    }

    /// WebGL2 disallows copying across element/non-element classes,
    /// even when both buffers are bound through the neutral copy targets.
    fn require_same_buffer_class(&self, source: u32, destination: u32) -> Result<()> {
        let source_class = self.objects.get(source, Kind::Buffer)?.buffer_target;
        let destination_class = self.objects.get(destination, Kind::Buffer)?.buffer_target;
        if (source_class == gl::ELEMENT_ARRAY_BUFFER)
            != (destination_class == gl::ELEMENT_ARRAY_BUFFER)
        {
            return Err(gl::INVALID_OPERATION);
        }
        Ok(())
    }

    /// Keep indexed-draw validation synchronized with native copies.
    fn copy_buffer_mirror(
        &mut self,
        (source, from): (u32, Range<usize>),
        (destination, to): (u32, Range<usize>),
    ) -> Result<()> {
        self.index_cache.remove(destination);
        let source = self.objects.get(source, Kind::Buffer)?;
        let copied = source.bytes[from].to_vec();
        let valid = source.buffer_mirror_valid;
        let destination = self.objects.get_mut(destination, Kind::Buffer)?;
        let whole = to == (0..destination.bytes.len());
        destination.bytes[to].copy_from_slice(&copied);
        destination.buffer_mirror_valid = valid && (destination.buffer_mirror_valid || whole);
        Ok(())
    }

    fn buffer_range(&self, id: u32, offset: usize, size: usize) -> Result<Range<usize>> {
        let capacity = self.objects.get(id, Kind::Buffer)?.bytes.len();
        offset
            .checked_add(size)
            .filter(|end| *end <= capacity)
            .map(|end| offset..end)
            .ok_or(gl::INVALID_VALUE)
    }

    pub(super) fn read_buffer(&mut self, command: &Command) -> Result<Vec<u8>> {
        if self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_OPERATION);
        }
        let target = command.u(0)?;
        let id = self.readable_buffer(target)?;
        let [offset, size] = nonnegative(command, 1)?;
        let range = self.buffer_range(id, offset, size)?;
        if range.len() > MAX_UPLOAD_BYTES {
            return Err(gl::OUT_OF_MEMORY);
        }
        let object = self.objects.get(id, Kind::Buffer)?;
        if range.is_empty() || object.buffer_mirror_valid {
            // This is the same initialized storage used for index validation,
            // not a guessed GPU result. Avoid a driver map/stall for buffers
            // whose contents have only been written through CPU uploads/copies.
            return Ok(object.bytes[range].to_vec());
        }
        let bytes = self.map_buffer_bytes(target, &range)?;
        let object = self.objects.get_mut(id, Kind::Buffer)?;
        if range == (0..object.bytes.len()) {
            self.index_cache.remove(id);
            object.bytes.copy_from_slice(&bytes);
            object.buffer_mirror_valid = true;
        }
        Ok(bytes)
    }

    fn readable_buffer(&self, target: u32) -> Result<u32> {
        let id = self.bound_buffer(target)?;
        if target == TRANSFORM_FEEDBACK && self.transform_feedback.any_active() {
            return Err(gl::INVALID_OPERATION);
        }
        self.validate_transform_buffer_use(target, id)?;
        Ok(id)
    }

    /// Copy what the driver holds, which waits for the GPU.
    fn map_buffer_bytes(&mut self, target: u32, range: &Range<usize>) -> Result<Vec<u8>> {
        let entries = self.core.as_ref().ok_or(gl::INVALID_OPERATION)?;
        let (map, unmap) = (entries.map_buffer, entries.unmap_buffer);
        // GL_MAP_READ_BIT only. The pointer stays on the native owner thread;
        // neither the realm nor renderer IPC receives mapped native storage.
        let pointer = unsafe { map(target, range.start as isize, range.len() as isize, 1) };
        self.driver_result()?;
        if pointer.is_null() {
            return Err(gl::OUT_OF_MEMORY);
        }
        let bytes =
            unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), range.len()) }.to_vec();
        // SAFETY: successful map on this target; copy completed before unmapping.
        let valid = unsafe { unmap(target) };
        self.driver_result()?;
        if valid == 0 {
            return Err(gl::INVALID_OPERATION);
        }
        Ok(bytes)
    }

    pub(super) fn detach_core_buffer(&mut self, id: u32) {
        for (target, binding) in &mut self.core_buffer_bindings {
            if *binding == id {
                *binding = 0;
                // SAFETY: fixed admitted buffer targets; no author pointer.
                unsafe {
                    gl::BindBuffer(*target, 0);
                }
            }
        }
    }
}

/// Consecutive byte offsets and sizes from `first` on.
fn nonnegative<const N: usize>(command: &Command, first: usize) -> Result<[usize; N]> {
    let mut values = [0; N];
    for (value, argument) in values.iter_mut().zip(first..) {
        *value = command
            .i
            .get(argument)
            .and_then(|value| usize::try_from(*value).ok())
            .filter(|value| *value <= isize::MAX as usize)
            .ok_or(gl::INVALID_VALUE)?;
    }
    Ok(values)
}
