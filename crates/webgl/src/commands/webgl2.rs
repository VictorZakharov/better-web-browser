//! Commands of the WebGL2 object and buffer interfaces; each one checks the version itself.
use super::*;

impl WebGl {
    pub(super) fn dispatch_webgl2_objects(&mut self, c: &Command) -> Option<Result<Value>> {
        Some(match c.op.as_str() {
            "deleteWebGl2Object" => self.delete_core_object_checked(c),
            "createTransformFeedback"
            | "deleteTransformFeedback"
            | "isTransformFeedback"
            | "bindTransformFeedback"
            | "beginTransformFeedback"
            | "endTransformFeedback"
            | "pauseTransformFeedback"
            | "resumeTransformFeedback" => self.transform_command(c),
            "transformFeedbackVaryings" | "getTransformFeedbackVarying" => {
                self.transform_varyings(c)
            }
            "fenceSync" | "deleteSync" | "isSync" | "clientWaitSync" | "waitSync"
            | "getSyncParameter" => self.sync_command(c),
            "createQuery" | "deleteQuery" | "isQuery" | "beginQuery" | "endQuery" | "getQuery"
            | "getQueryParameter" => self.query_object_command(c),
            "createSampler"
            | "bindSampler"
            | "deleteSampler"
            | "isSampler"
            | "samplerParameteri"
            | "samplerParameterf"
            | "getSamplerParameter" => self.sampler_command(c),
            _ => return None,
        })
    }

    /// Uniform blocks, buffer transfers and the split framebuffer targets.
    pub(super) fn dispatch_webgl2_buffers(&mut self, c: &Command) -> Option<Result<Value>> {
        Some(match c.op.as_str() {
            "bindBufferBase" | "bindBufferRange" | "getIndexedParameter" => {
                self.indexed_uniform_command(c)
            }
            "getUniformIndices"
            | "getFragDataLocation"
            | "getActiveUniforms"
            | "getUniformBlockIndex"
            | "getActiveUniformBlockParameter"
            | "getActiveUniformBlockName"
            | "uniformBlockBinding" => self.uniform_block_command(c),
            "copyBufferSubData" | "getBufferSubData" => self.core_buffer_command(c),
            "clearBufferfv" | "clearBufferiv" | "clearBufferuiv" | "clearBufferfi" => {
                self.typed_clear(c)
            }
            "renderbufferStorageMultisample" | "getInternalformatParameter" | "blitFramebuffer" => {
                self.multisample_command(c)
            }
            "framebufferTextureLayer" => self.core_attach_framebuffer(c).map(|()| Value::Null),
            "readBuffer" => self.core_read_buffer(c),
            "invalidateFramebuffer" | "invalidateSubFramebuffer" => self.invalidate_framebuffer(c),
            _ => return None,
        })
    }
}
