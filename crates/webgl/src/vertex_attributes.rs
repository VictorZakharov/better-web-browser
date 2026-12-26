//! Typed vertex input owns format, range metadata and constant-value classification.
use super::{ApiVersion, Command, Kind, Result, WebGl, gl};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ValueKind {
    Float,
    Signed,
    Unsigned,
}

#[derive(Clone)]
pub(super) struct Attribute {
    pub(super) buffer: u32,
    pub(super) size: u32,
    pub(super) width: u32,
    pub(super) integer: bool,
    pub(super) stride: u32,
    pub(super) offset: u32,
    pub(super) enabled: bool,
    pub(super) divisor: u32,
    pub(super) kind: u32,
    pub(super) normalized: bool,
}
impl Default for Attribute {
    fn default() -> Self {
        Self {
            buffer: 0,
            size: 16,
            width: 4,
            integer: false,
            stride: 0,
            offset: 0,
            enabled: false,
            divisor: 0,
            kind: gl::FLOAT,
            normalized: false,
        }
    }
}

impl Attribute {
    fn check_layout(&self, component: u32) -> Result<()> {
        if (packed_kind(self.kind) && self.width != 4)
            || !self.offset.is_multiple_of(component)
            || !self.stride.is_multiple_of(component)
            || (self.buffer == 0 && self.offset != 0)
        {
            return Err(gl::INVALID_OPERATION);
        }
        Ok(())
    }
}

/// Four components in one 2/10/10/10 word.
fn packed_kind(kind: u32) -> bool {
    [0x8368, 0x8d9f].contains(&kind)
}

fn integer_kind(kind: u32) -> bool {
    [
        gl::BYTE,
        gl::UNSIGNED_BYTE,
        gl::SHORT,
        gl::UNSIGNED_SHORT,
        gl::INT,
        gl::UNSIGNED_INT,
    ]
    .contains(&kind)
}

pub(super) fn component_bytes(kind: u32, api: ApiVersion) -> Result<u32> {
    match kind {
        gl::BYTE | gl::UNSIGNED_BYTE => Ok(1),
        gl::SHORT | gl::UNSIGNED_SHORT => Ok(2),
        gl::FLOAT => Ok(4),
        0x140b if api == ApiVersion::Two => Ok(2), // HALF_FLOAT, not HALF_FLOAT_OES
        gl::INT | gl::UNSIGNED_INT | 0x8368 | 0x8d9f if api == ApiVersion::Two => Ok(4),
        _ => Err(gl::INVALID_ENUM),
    }
}

impl WebGl {
    pub(super) fn vertex_pointer(&mut self, command: &Command) -> Result<Value> {
        let integer = command.op == "vertexAttribIPointer";
        if integer && self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_OPERATION);
        }
        let index = command.u(0)? as usize;
        let mut attribute = self.checked_attribute(command, index, integer)?;
        if self.array_buffer != 0 {
            self.objects.get(self.array_buffer, Kind::Buffer)?;
            self.set_native_pointer(index as u32, &attribute)?;
            self.driver_result()?;
        }
        // Null-at-zero updates logical state without ever installing client arrays.
        let previous = &self.attributes[index];
        attribute.enabled = previous.enabled;
        attribute.divisor = previous.divisor;
        self.objects
            .switch_buffer(previous.buffer, self.array_buffer)?;
        self.attributes[index] = attribute;
        Ok(Value::Null)
    }

    /// The format and range a pointer command declares for the bound array buffer.
    fn checked_attribute(
        &self,
        command: &Command,
        index: usize,
        integer: bool,
    ) -> Result<Attribute> {
        let [width, kind] = command.unsigned(1)?;
        let normalized = !integer && command.u(3)? != 0;
        let [stride, offset] = command.unsigned(if integer { 3 } else { 4 })?;
        if integer && !integer_kind(kind) {
            return Err(gl::INVALID_ENUM);
        }
        let component = component_bytes(kind, self.options.api)?;
        if !(1..=4).contains(&width) || stride > 255 || index >= self.attributes.len() {
            return Err(gl::INVALID_VALUE);
        }
        let attribute = Attribute {
            buffer: self.array_buffer,
            size: if packed_kind(kind) {
                4
            } else {
                width * component
            },
            width,
            integer,
            stride,
            offset,
            enabled: false,
            divisor: 0,
            kind,
            normalized,
        };
        attribute.check_layout(component)?;
        Ok(attribute)
    }

    /// Point the driver's array `index` into the bound array buffer.
    pub(super) fn set_native_pointer(&self, index: u32, attribute: &Attribute) -> Result<()> {
        let (width, stride) = (attribute.width as i32, attribute.stride as i32);
        let offset = attribute.offset as usize as *const _;
        // SAFETY: only initialized buffer-backed offsets; never a client pointer.
        // The draw boundary independently checks all consumed byte ranges.
        unsafe {
            if attribute.integer {
                let entry = self
                    .core
                    .as_ref()
                    .ok_or(gl::INVALID_OPERATION)?
                    .integer_pointer;
                entry(index, width, attribute.kind, stride, offset);
            } else {
                gl::VertexAttribPointer(
                    index,
                    width,
                    attribute.kind,
                    u8::from(attribute.normalized),
                    stride,
                    offset,
                );
            }
        }
        Ok(())
    }

    /// `vertexAttrib1f` to `vertexAttrib4f`; missing components are 0, 0 and 1.
    pub(super) fn float_attribute(&mut self, c: &Command) -> Result<Value> {
        let index = c.u(0)?;
        if index as usize >= self.attributes.len() {
            return Err(gl::INVALID_VALUE);
        }
        let mut values = [0.0, 0.0, 0.0, 1.0];
        let count = c.op.as_bytes()[12] - b'0';
        for (index, value) in values.iter_mut().enumerate().take(usize::from(count)) {
            *value = c.float(index)?;
        }
        unsafe {
            gl::VertexAttrib4fv(index, values.as_ptr());
        }
        self.driver_result()?;
        self.attribute_values[index as usize] = ValueKind::Float;
        self.driver_reply()
    }

    pub(super) fn integer_attribute(&mut self, command: &Command) -> Result<Value> {
        if self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_OPERATION);
        }
        let index = command.u(0)? as usize;
        if index >= self.attributes.len() {
            return Err(gl::INVALID_VALUE);
        }
        let core = self.core.as_ref().ok_or(gl::INVALID_OPERATION)?;
        let unsigned = matches!(
            command.op.as_str(),
            "vertexAttribI4ui" | "vertexAttribI4uiv"
        );
        let kind = if unsigned {
            let values = command.unsigned::<4>(1)?;
            // SAFETY: fixed four-component initialized vector and valid attribute slot.
            unsafe {
                (core.unsigned_attribute)(index as u32, values.as_ptr());
            }
            ValueKind::Unsigned
        } else {
            let values = command.signed::<4>(1)?;
            unsafe {
                (core.integer_attribute)(index as u32, values.as_ptr());
            }
            ValueKind::Signed
        };
        self.driver_result()?;
        self.attribute_values[index] = kind;
        Ok(Value::Null)
    }
}
