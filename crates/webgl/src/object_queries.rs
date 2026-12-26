//! Public object predicates are backed by the actual driver object lifecycle.
use super::{Command, Kind, Result, WebGl, gl, json};
use serde_json::Value;
impl WebGl {
    pub(super) fn object_query(&mut self, c: &Command) -> Result<Value> {
        let kind = match c.op.as_str() {
            "isBuffer" => Kind::Buffer,
            "isTexture" => Kind::Texture,
            "isFramebuffer" => Kind::Framebuffer,
            "isRenderbuffer" => Kind::Renderbuffer,
            "isShader" => Kind::Shader,
            _ => Kind::Program,
        };
        let Some(native) = self
            .objects
            .get(c.u(0)?, kind)
            .ok()
            .filter(|o| {
                !matches!(kind, Kind::Buffer | Kind::Texture | Kind::Renderbuffer)
                    || !o.pending_delete
            })
            .map(|o| o.native)
        else {
            return Ok(json!(false));
        };
        Ok(json!(unsafe { is_native(kind, native) } != 0))
    }
}

/// # Safety
/// The context that owns `native` is current.
unsafe fn is_native(kind: Kind, native: u32) -> u8 {
    unsafe {
        match kind {
            Kind::Buffer => gl::IsBuffer(native),
            Kind::Texture => gl::IsTexture(native),
            Kind::Framebuffer => gl::IsFramebuffer(native),
            Kind::Renderbuffer => gl::IsRenderbuffer(native),
            Kind::Shader => gl::IsShader(native),
            Kind::Program => gl::IsProgram(native),
            Kind::VertexArray | Kind::Sampler | Kind::Query | Kind::TransformFeedback => 0,
        }
    }
}
