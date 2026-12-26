//! Strict command boundary. No arbitrary GL entry point or pointer-valued parameter is exposed.
//! Each group below answers its own closed list of names and passes on the others.
use super::{ApiVersion, Command, Result, WebGl, gl, json};
use serde_json::Value;
mod fixed_state;
mod object_names;
mod ownership;
mod webgl2;

impl WebGl {
    fn dispatch_inner(&mut self, c: &Command, bytes: Option<&[u8]>) -> Result<Value> {
        self.invalidate_default_resolve(&c.op);
        // WebGL's default antialiased buffer resolves transparently for reads
        // and texture copies. Author multisample FBOs still require a blit.
        let _default_read = if matches!(
            c.op.as_str(),
            "readPixelsToBuffer" | "copyTexImage2D" | "copyTexSubImage2D" | "copyTexSubImage3D"
        ) {
            self.resolved_default_read()?
        } else {
            None
        };
        // Commands of an ordinary frame come first, so that they pass the fewest names.
        if let Some(result) = self.dispatch_frame_command(c, bytes) {
            return result;
        }
        if let Some(result) = self.dispatch_fixed_state(c) {
            return result;
        }
        self.dispatch_vertex_state(c)
            .or_else(|| self.dispatch_draw_extension(c))
            .or_else(|| self.dispatch_texture_transfer(c, bytes))
            .or_else(|| self.dispatch_webgl2_objects(c))
            .or_else(|| self.dispatch_webgl2_buffers(c))
            .or_else(|| self.dispatch_object_names(c))
            .or_else(|| self.dispatch_reads(c, bytes))
            .or_else(|| self.dispatch_context(c))
            .unwrap_or(Err(gl::INVALID_OPERATION))
    }

    /// Draws, and what a page sets between them.
    fn dispatch_frame_command(
        &mut self,
        c: &Command,
        bytes: Option<&[u8]>,
    ) -> Option<Result<Value>> {
        Some(match c.op.as_str() {
            "bindBuffer"
            | "bufferData"
            | "bufferSubData"
            | "vertexAttribPointer"
            | "enableVertexAttribArray"
            | "disableVertexAttribArray"
            | "drawArrays"
            | "drawElements" => self.buffer_command(c, bytes),
            "uniform1f" | "uniform2f" | "uniform3f" | "uniform4f" | "uniform1fv" | "uniform2fv"
            | "uniform3fv" | "uniform4fv" | "uniform1i" | "uniform2i" | "uniform3i"
            | "uniform4i" | "uniform1iv" | "uniform2iv" | "uniform3iv" | "uniform4iv"
            | "uniformMatrix2fv" | "uniformMatrix3fv" | "uniformMatrix4fv"
            | "getUniformLocation" => self.uniform_command(c),
            "bindTexture" | "activeTexture" | "texImage2D" | "texSubImage2D" | "texParameteri"
            | "texParameterf" | "generateMipmap" | "pixelStorei" | "getTexParameter"
            | "deleteTexture" => self.texture_command(c, bytes),
            "vertexAttribDivisor" | "drawArraysInstanced" | "drawElementsInstanced" => self
                .require_webgl2()
                .and_then(|()| self.instanced_command(c)),
            "vertexAttribDivisorANGLE"
            | "drawArraysInstancedANGLE"
            | "drawElementsInstancedANGLE" => self.instanced_command(c),
            "uniform1ui" | "uniform2ui" | "uniform3ui" | "uniform4ui" | "uniform1uiv"
            | "uniform2uiv" | "uniform3uiv" | "uniform4uiv" | "uniformMatrix2x3fv"
            | "uniformMatrix2x4fv" | "uniformMatrix3x2fv" | "uniformMatrix3x4fv"
            | "uniformMatrix4x2fv" | "uniformMatrix4x3fv" => self.core_uniform_command(c),
            "useProgram"
            | "shaderSource"
            | "compileShader"
            | "attachShader"
            | "detachShader"
            | "linkProgram"
            | "validateProgram"
            | "getShaderParameter"
            | "getProgramParameter"
            | "getShaderInfoLog"
            | "getProgramInfoLog"
            | "getAttribLocation"
            | "bindAttribLocation" => self.shader_command(c),
            "bindFramebuffer"
            | "deleteFramebuffer"
            | "bindRenderbuffer"
            | "deleteRenderbuffer"
            | "renderbufferStorage"
            | "framebufferTexture2D"
            | "framebufferRenderbuffer"
            | "checkFramebufferStatus"
            | "getRenderbufferParameter"
            | "getFramebufferAttachmentParameter" => self.framebuffer_command(c),
            _ => return None,
        })
    }

    /// Vertex arrays, constant attributes and draw-buffer routing.
    fn dispatch_vertex_state(&mut self, c: &Command) -> Option<Result<Value>> {
        Some(match c.op.as_str() {
            "createVertexArray" | "bindVertexArray" | "deleteVertexArray" | "isVertexArray" => self
                .require_webgl2()
                .and_then(|()| self.vertex_array_command(c)),
            "createVertexArrayOES"
            | "bindVertexArrayOES"
            | "deleteVertexArrayOES"
            | "isVertexArrayOES" => self.vertex_array_command(c),
            "vertexAttrib1f" | "vertexAttrib2f" | "vertexAttrib3f" | "vertexAttrib4f" => {
                self.float_attribute(c)
            }
            "vertexAttribIPointer" => self.vertex_pointer(c),
            "vertexAttribI4i" | "vertexAttribI4iv" | "vertexAttribI4ui" | "vertexAttribI4uiv" => {
                self.integer_attribute(c)
            }
            "drawRangeElements" => self.draw_range_elements(c),
            "drawBuffers" => self
                .require_webgl2()
                .and_then(|()| self.draw_buffers_command(c)),
            "drawBuffersWEBGL" => self.draw_buffers_command(c),
            _ => return None,
        })
    }

    /// Readbacks, state queries and copies out of a framebuffer.
    fn dispatch_reads(&mut self, c: &Command, bytes: Option<&[u8]>) -> Option<Result<Value>> {
        Some(match c.op.as_str() {
            "readPixelsToBuffer" => self.read_pixels_to_buffer(c, bytes),
            "copyTexImage2D" | "copyTexSubImage2D" => self.copy_texture(c),
            "getParameter"
            | "isEnabled"
            | "getBufferParameter"
            | "readPixels"
            | "getActiveUniform"
            | "getActiveAttrib"
            | "getShaderPrecisionFormat"
            | "getShaderSource"
            | "getAttachedShaders"
            | "getVertexAttrib"
            | "getVertexAttribOffset"
            | "getUniform" => self.query_command(c, bytes),
            _ => return None,
        })
    }

    /// The drawing buffer, the sticky errors and extension negotiation.
    fn dispatch_context(&mut self, c: &Command) -> Option<Result<Value>> {
        Some(match c.op.as_str() {
            "drawingBufferSize" => Ok(json!([self.surface.width, self.surface.height])),
            "drawingBufferDirty" => Ok(json!(self.surface.presentation_dirty)),
            "resizeCanvas" => self.resize_canvas(c),
            "resize" => self.resize(c),
            "supportedExtensions" | "enableExtension" => self.extension_command(c),
            "bridgeError" => c.u(0).map(|error| {
                self.error(error);
                Value::Null
            }),
            "presented" => {
                self.presented();
                self.driver_reply()
            }
            "getError" => {
                let _ = self.driver_result();
                Ok(json!(self.errors.pop_front().unwrap_or(gl::NO_ERROR)))
            }
            _ => return None,
        })
    }

    fn require_webgl2(&self) -> Result<()> {
        if self.options.api == ApiVersion::Two {
            Ok(())
        } else {
            Err(gl::INVALID_OPERATION)
        }
    }
}
