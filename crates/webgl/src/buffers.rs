//! Buffer-only attributes with checked byte ranges before any driver draw call.
use super::{Command, Kind, MAX_DRAW_VERTICES, Result, WebGl, gl};
use serde_json::Value;

pub(super) use super::vertex_attributes::Attribute;
impl WebGl {
    pub(super) fn buffer_command(&mut self, c: &Command, bytes: Option<&[u8]>) -> Result<Value> {
        match c.op.as_str() {
            "bindBuffer" => self.bind_buffer(c),
            "bufferData" => self.buffer_data(c, bytes.map(std::borrow::Cow::Borrowed)),
            "bufferSubData" => self.buffer_sub_data(c, bytes),
            "vertexAttribPointer" => self.vertex_pointer(c),
            "enableVertexAttribArray" | "disableVertexAttribArray" => self.set_attribute_enabled(c),
            "drawArrays" => self.draw_arrays(c),
            "drawElements" => self.draw_elements(c),
            _ => Err(gl::INVALID_OPERATION),
        }
    }

    fn bind_buffer(&mut self, c: &Command) -> Result<Value> {
        let target = c.u(0)?;
        let id = c.u(1)?;
        let native = self.objects.bindable_name(id, Kind::Buffer)?;
        if !self.buffer_target_allowed(target) {
            return Err(gl::INVALID_ENUM);
        }
        let class = self.buffer_class(id, target)?;
        unsafe {
            gl::BindBuffer(target, native);
        }
        self.driver_result()?;
        if id != 0 {
            self.objects.get_mut(id, Kind::Buffer)?.buffer_target = class;
        }
        self.record_buffer_binding(target, id)?;
        self.driver_reply()
    }

    fn buffer_target_allowed(&self, target: u32) -> bool {
        [gl::ARRAY_BUFFER, gl::ELEMENT_ARRAY_BUFFER].contains(&target)
            || self.options.api == super::ApiVersion::Two
                && super::core_buffers::extra_target(target)
    }

    /// The class a buffer has after binding it to `target`; a class never changes.
    fn buffer_class(&self, id: u32, target: u32) -> Result<u32> {
        if id == 0 {
            return Ok(0);
        }
        let previous = self.objects.get(id, Kind::Buffer)?.buffer_target;
        let requested = super::core_buffers::classification(target);
        // Copy targets preserve an established class, but a first
        // copy-target binding establishes the "other data" class.
        // WebGL2 §5.1 Buffer Object Binding.
        match (previous, requested) {
            (0, 0) => Ok(gl::ARRAY_BUFFER),
            (established, 0) => Ok(established),
            (0, _) => Ok(requested),
            _ if previous == requested => Ok(requested),
            _ => Err(gl::INVALID_OPERATION),
        }
    }

    fn record_buffer_binding(&mut self, target: u32, id: u32) -> Result<()> {
        match target {
            gl::ARRAY_BUFFER => self.array_buffer = id,
            gl::ELEMENT_ARRAY_BUFFER => {
                self.objects.switch_buffer(self.element_buffer, id)?;
                self.element_buffer = id;
            }
            _ => {
                self.core_buffer_bindings.insert(target, id);
            }
        }
        Ok(())
    }

    fn buffer_sub_data(&mut self, c: &Command, bytes: Option<&[u8]>) -> Result<Value> {
        let target = c.u(0)?;
        let id = self.bound_buffer(target)?;
        self.validate_transform_buffer_use(target, id)?;
        let offset = c.u(1)? as usize;
        let data = bytes.ok_or(gl::INVALID_VALUE)?;
        let end = offset
            .checked_add(data.len())
            .filter(|end| {
                let capacity = self.objects.get(id, Kind::Buffer);
                capacity.is_ok_and(|object| *end <= object.bytes.len())
            })
            .ok_or(gl::INVALID_VALUE)?;
        unsafe {
            gl::BufferSubData(
                target,
                offset as isize,
                data.len() as isize,
                data.as_ptr().cast(),
            );
        }
        self.driver_result()?;
        self.index_cache.remove(id);
        let object = self.objects.get_mut(id, Kind::Buffer)?;
        object.bytes[offset..end].copy_from_slice(data);
        if offset == 0 && end == object.bytes.len() {
            object.buffer_mirror_valid = true;
        }
        self.driver_reply()
    }

    fn set_attribute_enabled(&mut self, c: &Command) -> Result<Value> {
        let index = c.u(0)? as usize;
        let attribute = self.attributes.get_mut(index).ok_or(gl::INVALID_VALUE)?;
        attribute.enabled = c.op == "enableVertexAttribArray";
        unsafe {
            if attribute.enabled {
                gl::EnableVertexAttribArray(index as u32);
            } else {
                gl::DisableVertexAttribArray(index as u32);
            }
        }
        self.driver_reply()
    }

    fn draw_arrays(&mut self, c: &Command) -> Result<Value> {
        let (mode, first, count) = checked_array_draw(c)?;
        if count != 0 {
            self.validate_attributes(first + (count - 1))?;
        }
        self.validate_program()?;
        let captured = self.prepare_transform_capture(mode, false, std::iter::once((count, 1)))?;
        {
            let _sampling = self.sampling_guard()?;
            self.validate_framebuffer()?;
            self.native_draw_arrays(mode, first as i32, count as i32, None);
            self.driver_result()?;
            self.record_transform_capture(captured);
        }
        // Restoring the sampling state above may report an error of its own.
        self.driver_reply()
    }

    fn draw_elements(&mut self, c: &Command) -> Result<Value> {
        let mode = checked_mode(c.u(0)?)?;
        let count = c.u(1)? as usize;
        let [kind, offset] = c.unsigned(2)?;
        let offset = offset as usize;
        let size = self.index_size(kind)?;
        check_element_draw(count, offset, size)?;
        if count == 0 {
            self.validate_program()?;
            return Ok(Value::Null);
        }
        if let Some(maximum) = self.maximum_index(count, size, offset)? {
            self.validate_attributes(maximum)?;
        }
        self.draw_validated_elements(mode, count, kind, offset)?;
        self.driver_reply()
    }

    fn draw_validated_elements(
        &mut self,
        mode: u32,
        count: usize,
        kind: u32,
        offset: usize,
    ) -> Result<()> {
        self.validate_program()?;
        let _sampling = self.sampling_guard()?;
        self.validate_framebuffer()?;
        self.native_draw_elements(mode, count as i32, kind, offset, None);
        Ok(())
    }

    pub(super) fn bound_buffer(&self, target: u32) -> Result<u32> {
        let id = match target {
            gl::ARRAY_BUFFER => self.array_buffer,
            gl::ELEMENT_ARRAY_BUFFER => self.element_buffer,
            _ if self.options.api == super::ApiVersion::Two
                && super::core_buffers::extra_target(target) =>
            {
                *self.core_buffer_bindings.get(&target).unwrap_or(&0)
            }
            _ => return Err(gl::INVALID_ENUM),
        };
        self.objects.get(id, Kind::Buffer)?;
        Ok(id)
    }
    pub(super) fn validate_program(&self) -> Result<()> {
        self.validate_transform_draw()?;
        let program = self.objects.get(self.program, Kind::Program)?;
        let mut linked = 0;
        unsafe {
            gl::GetProgramiv(program.native, gl::LINK_STATUS, &mut linked);
        }
        if linked == 0 {
            Err(gl::INVALID_OPERATION)
        } else {
            Ok(())
        }
    }
}
/// Mode, first vertex and vertex count, with the last vertex in the driver's range.
fn checked_array_draw(c: &Command) -> Result<(u32, u32, u32)> {
    let mode = checked_mode(c.u(0)?)?;
    let [first, count] = c.unsigned(1)?;
    if count > MAX_DRAW_VERTICES
        || first
            .checked_add(count.saturating_sub(1))
            .is_none_or(|end| end > i32::MAX as u32)
    {
        return Err(gl::INVALID_VALUE);
    }
    Ok((mode, first, count))
}

fn check_element_draw(count: usize, offset: usize, size: usize) -> Result<()> {
    if count > MAX_DRAW_VERTICES as usize {
        return Err(gl::INVALID_VALUE);
    }
    if !offset.is_multiple_of(size) {
        return Err(gl::INVALID_OPERATION);
    }
    Ok(())
}

pub(super) fn checked_mode(mode: u32) -> Result<u32> {
    if [
        gl::POINTS,
        gl::LINES,
        gl::LINE_LOOP,
        gl::LINE_STRIP,
        gl::TRIANGLES,
        gl::TRIANGLE_STRIP,
        gl::TRIANGLE_FAN,
    ]
    .contains(&mode)
    {
        Ok(mode)
    } else {
        Err(gl::INVALID_ENUM)
    }
}
