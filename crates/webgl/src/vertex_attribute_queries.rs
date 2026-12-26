//! Pointer/state reflection uses browser ownership; constants use fixed native output sizes.
use super::{ApiVersion, Command, Result, WebGl, gl, json, vertex_attributes::ValueKind};
use serde_json::Value;

const ARRAY_INTEGER: u32 = 0x88fd;
const ARRAY_DIVISOR: u32 = 0x88fe;

impl WebGl {
    pub(super) fn vertex_attribute_query(&mut self, command: &Command) -> Result<Value> {
        let index = command.u(0)?;
        let attribute = self
            .attributes
            .get(index as usize)
            .ok_or(gl::INVALID_VALUE)?;
        let pname = command.u(1)?;
        if command.op == "getVertexAttribOffset" {
            if pname != gl::VERTEX_ATTRIB_ARRAY_POINTER {
                return Err(gl::INVALID_ENUM);
            }
            return Ok(json!(attribute.offset));
        }
        Ok(match pname {
            ARRAY_DIVISOR if self.extensions.instancing => json!(attribute.divisor),
            ARRAY_INTEGER if self.options.api == ApiVersion::Two => json!(attribute.integer),
            gl::CURRENT_VERTEX_ATTRIB => return self.constant_attribute(index),
            _ => attribute.array_state(pname).ok_or(gl::INVALID_ENUM)?,
        })
    }

    fn constant_attribute(&mut self, index: u32) -> Result<Value> {
        let (kind, values) = match self.attribute_values[index as usize] {
            ValueKind::Float => {
                let mut values = [0f32; 4];
                // SAFETY: CURRENT_VERTEX_ATTRIB writes exactly four components.
                unsafe {
                    gl::GetVertexAttribfv(index, gl::CURRENT_VERTEX_ATTRIB, values.as_mut_ptr());
                }
                ("float", json!(values.map(super::float_values::encode)))
            }
            ValueKind::Signed => {
                let core = self.core.as_ref().ok_or(gl::INVALID_OPERATION)?;
                let mut values = [0i32; 4];
                let output = values.as_mut_ptr();
                unsafe {
                    (core.get_integer_attribute)(index, gl::CURRENT_VERTEX_ATTRIB, output);
                }
                ("int", json!(values))
            }
            ValueKind::Unsigned => {
                let core = self.core.as_ref().ok_or(gl::INVALID_OPERATION)?;
                let mut values = [0u32; 4];
                let output = values.as_mut_ptr();
                unsafe {
                    (core.get_unsigned_attribute)(index, gl::CURRENT_VERTEX_ATTRIB, output);
                }
                ("uint", json!(values))
            }
        };
        self.driver_result()?;
        Ok(if self.options.api == ApiVersion::One {
            values
        } else {
            json!({"kind":kind,"values":values})
        })
    }
}

impl super::vertex_attributes::Attribute {
    fn array_state(&self, pname: u32) -> Option<Value> {
        Some(match pname {
            gl::VERTEX_ATTRIB_ARRAY_BUFFER_BINDING => json!(self.buffer),
            gl::VERTEX_ATTRIB_ARRAY_ENABLED => json!(self.enabled),
            gl::VERTEX_ATTRIB_ARRAY_SIZE => json!(self.width),
            gl::VERTEX_ATTRIB_ARRAY_STRIDE => json!(self.stride),
            gl::VERTEX_ATTRIB_ARRAY_TYPE => json!(self.kind),
            gl::VERTEX_ATTRIB_ARRAY_NORMALIZED => json!(self.normalized),
            _ => return None,
        })
    }
}
