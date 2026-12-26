//! Indexed uniform ranges retain their buffers and track base-vs-range semantics.
use super::{ApiVersion, Command, Kind, Result, WebGl, gl};
use serde_json::{Value, json};
const UNIFORM: u32 = super::core_buffers::UNIFORM;

#[derive(Clone, Copy, Default)]
pub(super) struct Binding {
    pub id: u32,
    pub offset: usize,
    pub size: Option<usize>,
}
pub(super) struct Bindings(pub Vec<Binding>);
impl Bindings {
    pub(super) fn new(api: ApiVersion) -> std::result::Result<Self, String> {
        if api == ApiVersion::One {
            return Ok(Self(Vec::new()));
        }
        let mut count = 0;
        unsafe { gl::GetIntegerv(0x8a2f, &mut count) };
        if !(1..=128).contains(&count) {
            return Err("ANGLE indexed uniform limit is outside the admitted bound".into());
        }
        Ok(Self(vec![Binding::default(); count as usize]))
    }
}

/// What `getIndexedParameter` asks about a binding point.
pub(super) enum Aspect {
    Buffer,
    Offset,
    Size,
}

/// A new binding with the driver's name of its buffer.
pub(super) struct Request {
    pub binding: Binding,
    pub native: u32,
}

/// The byte offset and size of `bindBufferRange`.
fn requested_range(c: &Command) -> Result<(usize, usize)> {
    let argument = |index| {
        c.i.get(index)
            .and_then(|value| usize::try_from(*value).ok())
            .ok_or(gl::INVALID_VALUE)
    };
    let (offset, size) = (argument(3)?, argument(4)?);
    // GLES3 permits specifying the indexed range before allocating
    // bufferData. Storage sufficiency is validated when drawing,
    // not when binding. Keep pointer-size arithmetic representable.
    if size == 0
        || offset
            .checked_add(size)
            .is_none_or(|end| end > isize::MAX as usize)
    {
        return Err(gl::INVALID_VALUE);
    }
    Ok((offset, size))
}

fn uniform_range_aligned(offset: usize, _size: usize) -> bool {
    let mut alignment = 0;
    unsafe { gl::GetIntegerv(0x8a34, &mut alignment) };
    alignment >= 1 && offset.is_multiple_of(alignment as usize)
}

impl WebGl {
    pub(super) fn indexed_uniform_command(&mut self, c: &Command) -> Result<Value> {
        if self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_OPERATION);
        }
        let target = c.u(0)?;
        let index = c.u(1)? as usize;
        let query = c.op == "getIndexedParameter";
        if target == super::core_buffers::TRANSFORM_FEEDBACK
            || query && [0x8c8f, 0x8c84, 0x8c85].contains(&target)
        {
            return self.transform_buffer_command(c);
        }
        if query {
            return self.indexed_parameter(c, target, index);
        }
        if target != UNIFORM {
            return Err(gl::INVALID_ENUM);
        }
        let previous = self.indexed_uniform(index)?;
        let request = self.indexed_request(c, uniform_range_aligned)?;
        let base = c.op == "bindBufferBase";
        self.bind_indexed(UNIFORM, index, &request, previous, base)?;
        self.indexed_uniforms.0[index] = request.binding;
        // Both indexed binding APIs also change the generic target binding.
        self.core_buffer_bindings
            .insert(UNIFORM, request.binding.id);
        Ok(Value::Null)
    }

    fn indexed_uniform(&self, index: usize) -> Result<Binding> {
        self.indexed_uniforms
            .0
            .get(index)
            .copied()
            .ok_or(gl::INVALID_VALUE)
    }

    fn indexed_parameter(&mut self, c: &Command, target: u32, index: usize) -> Result<Value> {
        let aspect = match target {
            0x8a28 => Aspect::Buffer,
            0x8a29 => Aspect::Offset,
            0x8a2a => Aspect::Size,
            _ if super::indexed_blend::query_allowed(target) && self.extensions.indexed_blend => {
                return self.indexed_blend_command(c);
            }
            _ => return Err(gl::INVALID_ENUM),
        };
        self.indexed_binding_value(self.indexed_uniform(index)?, aspect)
    }

    pub(super) fn indexed_binding_value(&self, binding: Binding, aspect: Aspect) -> Result<Value> {
        Ok(match aspect {
            Aspect::Buffer => super::objects::binding_value(binding.id),
            Aspect::Offset => json!(binding.offset),
            Aspect::Size if binding.id == 0 => json!(0),
            Aspect::Size => {
                let whole = self.objects.get(binding.id, Kind::Buffer)?.bytes.len();
                json!(binding.size.unwrap_or(whole))
            }
        })
    }

    /// Read the buffer argument and, for `bindBufferRange`, a range `aligned` accepts.
    pub(super) fn indexed_request(
        &self,
        c: &Command,
        aligned: fn(usize, usize) -> bool,
    ) -> Result<Request> {
        let id = c.u(2)?;
        let native = self.objects.name(id, Kind::Buffer)?;
        let mut binding = Binding {
            id,
            ..Binding::default()
        };
        if id != 0 {
            let object = self.objects.get(id, Kind::Buffer)?;
            if object.pending_delete || object.buffer_target == gl::ELEMENT_ARRAY_BUFFER {
                return Err(gl::INVALID_OPERATION);
            }
            if c.op == "bindBufferRange" {
                let (offset, size) = requested_range(c)?;
                if !aligned(offset, size) {
                    return Err(gl::INVALID_VALUE);
                }
                binding.offset = offset;
                binding.size = Some(size);
            }
        }
        Ok(Request { binding, native })
    }

    /// Bind in the driver, and move the reference from the previous buffer to the new one.
    pub(super) fn bind_indexed(
        &mut self,
        target: u32,
        index: usize,
        request: &Request,
        previous: Binding,
        base: bool,
    ) -> Result<()> {
        let core = self.core.as_ref().ok_or(gl::INVALID_OPERATION)?;
        let &Request { binding, native } = request;
        unsafe {
            if base {
                (core.indexed_buffer_base)(target, index as u32, native);
            } else {
                let (offset, size) = (binding.offset as isize, binding.size.unwrap_or(0) as isize);
                (core.indexed_buffer_range)(target, index as u32, native, offset, size);
            }
        }
        self.driver_result()?;
        self.objects.switch_buffer(previous.id, binding.id)?;
        if binding.id != 0 {
            self.objects
                .get_mut(binding.id, Kind::Buffer)?
                .buffer_target = gl::ARRAY_BUFFER;
        }
        Ok(())
    }

    pub(super) fn detach_indexed_uniform(&mut self, id: u32) -> Result<()> {
        if self.options.api == ApiVersion::One {
            return Ok(());
        }
        let function = self
            .core
            .as_ref()
            .ok_or(gl::INVALID_OPERATION)?
            .indexed_buffer_base;
        for (index, binding) in self.indexed_uniforms.0.iter_mut().enumerate() {
            if binding.id == id {
                unsafe { function(UNIFORM, index as u32, 0) };
                self.objects.switch_buffer(id, 0)?;
                *binding = Binding::default();
            }
        }
        // BindBufferBase also alters the generic binding, unlike deletion of an
        // indexed reference. Restore a different live generic buffer, if any.
        let generic = *self.core_buffer_bindings.get(&UNIFORM).unwrap_or(&0);
        let native = self.objects.name(generic, Kind::Buffer)?;
        unsafe { gl::BindBuffer(UNIFORM, native) };
        self.driver_result()?;
        Ok(())
    }
}
