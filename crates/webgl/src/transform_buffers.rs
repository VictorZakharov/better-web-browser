//! Object-local capture buffer bindings retain browser storage until detached.
use super::indexed_uniform_buffers::{Aspect, Binding};
use super::{ApiVersion, Command, Kind, Result, WebGl, gl};
use serde_json::Value;
const TARGET: u32 = super::core_buffers::TRANSFORM_FEEDBACK;
/// Range declarations do not require existing storage;
/// ANGLE's WebGL draw validation checks capture capacity.
fn capture_range_aligned(offset: usize, size: usize) -> bool {
    offset.is_multiple_of(4) && size.is_multiple_of(4)
}

impl WebGl {
    pub(super) fn transform_buffer_command(&mut self, c: &Command) -> Result<Value> {
        if self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_OPERATION);
        }
        let target = c.u(0)?;
        let index = c.u(1)? as usize;
        let record = self.transform_feedback.current();
        let previous = *record.bindings.get(index).ok_or(gl::INVALID_VALUE)?;
        if c.op == "getIndexedParameter" {
            let aspect = match target {
                0x8c8f => Aspect::Buffer,
                0x8c84 => Aspect::Offset,
                0x8c85 => Aspect::Size,
                _ => return Err(gl::INVALID_ENUM),
            };
            return self.indexed_binding_value(previous, aspect);
        }
        if target != TARGET {
            return Err(gl::INVALID_ENUM);
        }
        if record.active {
            return Err(gl::INVALID_OPERATION);
        }
        self.bind_transform_buffer(c, index, previous)
    }

    fn bind_transform_buffer(
        &mut self,
        c: &Command,
        index: usize,
        previous: Binding,
    ) -> Result<Value> {
        let request = self.indexed_request(c, capture_range_aligned)?;
        let id = request.binding.id;
        let base = c.op == "bindBufferBase" || id == 0;
        self.bind_indexed(TARGET, index, &request, previous, base)?;
        self.transform_feedback.current_mut().bindings[index] = request.binding;
        self.core_buffer_bindings.insert(TARGET, id);
        Ok(Value::Null)
    }

    pub(super) fn detach_transform_buffer(&mut self, id: u32) -> Result<()> {
        if self.options.api == ApiVersion::One {
            return Ok(());
        }
        let bound = self.transform_feedback.bound;
        let record = self.transform_feedback.records.get_mut(&bound).unwrap();
        let native_deleted = self.objects.get(id, Kind::Buffer)?.native_deleted;
        let function = self.core.as_ref().unwrap().indexed_buffer_base;
        for (index, binding) in record.bindings.iter_mut().enumerate() {
            if binding.id == id {
                // DeleteBuffers already detached the native current container.
                // Rebinding its active capture would itself be an invalid call.
                if !native_deleted {
                    if record.active {
                        return Err(gl::INVALID_OPERATION);
                    }
                    unsafe { function(TARGET, index as u32, 0) };
                }
                self.objects.release(id);
                *binding = Binding::default();
            }
        }
        let generic = *self.core_buffer_bindings.get(&TARGET).unwrap_or(&0);
        let generic = if generic == id { 0 } else { generic };
        unsafe { gl::BindBuffer(TARGET, self.objects.name(generic, Kind::Buffer)?) };
        self.driver_result()
    }
}
