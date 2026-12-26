//! Typed clears/read pairs retain integer signedness and HDR color values.
use super::framebuffer_guard::READ;
use super::{ApiVersion, Command, Result, WebGl, gl};
use serde_json::Value;
const COLOR: u32 = 0x1800;
const DEPTH: u32 = 0x1801;
const STENCIL: u32 = 0x1802;

impl WebGl {
    pub(super) fn typed_clear(&mut self, c: &Command) -> Result<Value> {
        if self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_OPERATION);
        }
        let buffer = c.u(0)?;
        let index = c.n(1)?;
        require_clear_buffer(&c.op, buffer)?;
        let buffers = if buffer == COLOR {
            self.extensions.max_draw_buffers
        } else {
            1
        };
        if index < 0 || index as u32 >= buffers {
            return Err(gl::INVALID_VALUE);
        }
        self.validate_framebuffer()?;
        self.native_typed_clear(c, buffer, index)?;
        self.driver_reply()
    }

    /// ANGLE's enabled WebGL compatibility validator checks the attachment's
    /// component type against the chosen clear overload before accessing it.
    /// The arrays below always have that overload's exact native width.
    fn native_typed_clear(&self, c: &Command, buffer: u32, index: i32) -> Result<()> {
        let core = self.core.as_ref().ok_or(gl::INVALID_OPERATION)?;
        let count = if buffer == COLOR { 4 } else { 1 };
        match c.op.as_str() {
            "clearBufferfv" => {
                let values = clear_values(count, |i| c.float(i))?;
                unsafe { (core.clear_float)(buffer, index, values.as_ptr()) };
            }
            "clearBufferiv" => {
                let values = clear_values(count, |i| c.n(i + 2))?;
                unsafe { (core.clear_signed)(buffer, index, values.as_ptr()) };
            }
            "clearBufferuiv" => {
                let values = clear_values(count, |i| c.u(i + 2))?;
                unsafe { (core.clear_unsigned)(buffer, index, values.as_ptr()) };
            }
            _ => unsafe { (core.clear_depth_stencil)(buffer, index, c.float(0)?, c.n(2)?) },
        }
        Ok(())
    }

    pub(super) fn core_read_pair(&mut self, format: u32, kind: u32) -> Result<usize> {
        // GLES3 §4.3.2 distinguishes an unknown read enum from a known pair
        // unsupported by the selected color attachment. Upload-only depth,
        // luminance and packed-depth enums must not reach the latter check.
        super::core_texture_formats::validate_read_enums(format, kind)?;
        self.validate_read_framebuffer()?;
        if self.normalized_read_pair(format, kind)? {
            return Ok(8);
        }
        let component = self.read_component_type()?;
        let mandatory = match component {
            gl::INT => (super::core_texture_formats::RGBA_INTEGER, gl::INT, 16),
            gl::UNSIGNED_INT => (
                super::core_texture_formats::RGBA_INTEGER,
                gl::UNSIGNED_INT,
                16,
            ),
            gl::FLOAT => (gl::RGBA, gl::FLOAT, 16),
            _ => (gl::RGBA, gl::UNSIGNED_BYTE, 4),
        };
        if (format, kind) == (mandatory.0, mandatory.1) {
            return Ok(mandatory.2);
        }
        self.require_native_read_pair(format, kind)?;
        super::core_texture_formats::read_bytes(format, kind)
    }

    /// The component type of the selected color image.
    fn read_component_type(&mut self) -> Result<u32> {
        if self.read_framebuffer == 0 {
            return Ok(0x8c17);
        }
        let framebuffer = self
            .objects
            .get(self.read_framebuffer, super::Kind::Framebuffer)?;
        let route = framebuffer.read_buffer;
        // A complete framebuffer can select a legal COLOR_ATTACHMENTi
        // with no image. Reading it is INVALID_OPERATION, not the enum
        // error from querying that absent attachment's component type.
        // GLES3 §4.3.2; shared by client-memory and pixel-pack overloads.
        if route == gl::NONE || !framebuffer.framebuffer_attachments.contains_key(&route) {
            return Err(gl::INVALID_OPERATION);
        }
        let mut component = 0;
        unsafe { gl::GetFramebufferAttachmentParameteriv(READ, route, 0x8211, &mut component) };
        self.driver_result()?;
        Ok(component as u32)
    }

    /// Beside the mandatory pair, the driver supports exactly one other.
    fn require_native_read_pair(&mut self, format: u32, kind: u32) -> Result<()> {
        let mut native_format = 0;
        let mut native_kind = 0;
        unsafe {
            gl::GetIntegerv(0x8b9b, &mut native_format);
            gl::GetIntegerv(0x8b9a, &mut native_kind);
        }
        self.driver_result()?;
        if (format, kind) != (native_format as u32, native_kind as u32) {
            return Err(gl::INVALID_OPERATION);
        }
        Ok(())
    }
}

fn require_clear_buffer(op: &str, buffer: u32) -> Result<()> {
    let valid = match op {
        "clearBufferfv" => [COLOR, DEPTH].contains(&buffer),
        "clearBufferiv" => [COLOR, STENCIL].contains(&buffer),
        "clearBufferuiv" => buffer == COLOR,
        "clearBufferfi" => buffer == 0x84f9,
        _ => false,
    };
    if valid { Ok(()) } else { Err(gl::INVALID_ENUM) }
}

/// The first `count` components; the driver reads no others.
fn clear_values<T: Copy + Default>(
    count: usize,
    component: impl Fn(usize) -> Result<T>,
) -> Result<[T; 4]> {
    let mut values = [T::default(); 4];
    for (index, value) in values.iter_mut().enumerate().take(count) {
        *value = component(index)?;
    }
    Ok(values)
}
