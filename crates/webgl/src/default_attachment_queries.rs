//! Reflect actual private storage without exposing its texture/renderbuffer names.
//! GLES3 §6.1.13 uses BACK, DEPTH, STENCIL for the logical default framebuffer.
use super::core_attachment_queries::{REFLECTED, TEXTURE_LAYER};
use super::{Command, Result, WebGl, gl, json};
use serde_json::Value;

impl WebGl {
    pub(super) fn default_attachment_parameter(&mut self, c: &Command) -> Result<Value> {
        let [target, point, pname] = c.unsigned(0)?;
        if !REFLECTED.contains(&pname) {
            return Err(gl::INVALID_ENUM);
        }
        let (native, exists) = self.default_attachment(point)?;
        if pname == gl::FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE {
            return Ok(json!(if exists { 0x8218 } else { gl::NONE }));
        }
        if !exists {
            return if pname == gl::FRAMEBUFFER_ATTACHMENT_OBJECT_NAME {
                Ok(Value::Null)
            } else {
                Err(gl::INVALID_OPERATION)
            };
        }
        // Default storage is not an author texture or renderbuffer. Neither a
        // native object name nor an invented browser handle may escape here.
        if [
            gl::FRAMEBUFFER_ATTACHMENT_OBJECT_NAME,
            gl::FRAMEBUFFER_ATTACHMENT_TEXTURE_LEVEL,
            gl::FRAMEBUFFER_ATTACHMENT_TEXTURE_CUBE_MAP_FACE,
            TEXTURE_LAYER,
        ]
        .contains(&pname)
        {
            return Err(gl::INVALID_ENUM);
        }
        self.native_attachment_parameter(target, native, pname)
    }

    /// The private attachment behind a public point, and whether the page asked for it.
    fn default_attachment(&self, point: u32) -> Result<(u32, bool)> {
        match point {
            gl::BACK => Ok((gl::COLOR_ATTACHMENT0, true)),
            0x1801 => Ok((gl::DEPTH_ATTACHMENT, self.options.depth)),
            0x1802 => Ok((gl::STENCIL_ATTACHMENT, self.options.stencil)),
            // An author framebuffer's points do not exist in the default one.
            _ => Err(self
                .require_attachment_point(point)
                .err()
                .unwrap_or(gl::INVALID_OPERATION)),
        }
    }
}
