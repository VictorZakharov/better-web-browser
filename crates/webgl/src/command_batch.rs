//! Bounded, ordered void commands; observations always drain the native owner.
//! WebGL setters return no value. Their GL errors remain observable in command
//! order through getError, rather than needing a thread round trip per setter.
// Setters retain bounded ownership while amortizing native-thread handoffs.
// Observations and task boundaries drain earlier commands regardless of size.
const MAX_COMMANDS: usize = 128;
const MAX_COMMAND_BYTES: usize = 1024;
use crate::numeric_packet::Packet;
mod numeric;
mod uploads;
pub use numeric::{MAX_NUMERIC_VALUES, MAX_UNIFORM_FLOATS, NumericCommand, large_float_uniform};

pub(super) enum Entry {
    Json(String),
    Numeric(NumericCommand),
    Upload(String, Vec<u8>),
    /// A page's own batch, still packed.
    Packet(Packet),
    /// Makes an object under a name the caller has already handed out.
    Named(u32, String),
}

/// Every context `entry` of context `id` belongs to.
pub(super) fn contexts<'a>((id, entry): &'a (u32, Entry)) -> &'a [u32] {
    match entry {
        Entry::Packet(packet) => packet.contexts(),
        _ => std::slice::from_ref(id),
    }
}

#[derive(Default)]
pub(super) struct Pending {
    commands: Vec<(u32, Entry)>,
    /// Commands within the packets above, less one for each packet.
    packed: usize,
    upload_bytes: usize,
}

impl Pending {
    pub(super) fn candidate(source: &str) -> bool {
        // Only the canonical bridge encoding takes this optimization. Other
        // encodings still execute normally. The complete command is parsed and
        // validated by the native owner, including duplicate/unknown fields.
        let Some(tail) = source.strip_prefix("{\"op\":\"") else {
            return false;
        };
        let Some((name, suffix)) = tail.split_once('"') else {
            return false;
        };
        if !suffix.starts_with([',', '}']) {
            return false;
        }
        // A shader's text counts against the queue like an upload.
        source.len() <= MAX_COMMAND_BYTES && (Self::operation(name) || Self::text_operation(name))
            || name == "shaderSource" && uploads::queueable(source.len())
    }

    /// Reply-free commands that are never sent as packed numbers.
    fn text_operation(name: &str) -> bool {
        matches!(
            name,
            "flush" | "presented" | "shaderSource" | "bindAttribLocation"
        )
    }

    pub(super) fn operation(name: &str) -> bool {
        matches!(
            name,
            "bindBuffer"
                | "bufferData"
                | "bindBufferBase"
                | "bindBufferRange"
                | "bindTexture"
                | "activeTexture"
                | "texParameteri"
                | "texParameterf"
                | "bindFramebuffer"
                | "bindRenderbuffer"
                | "framebufferTexture2D"
                | "framebufferTextureLayer"
                | "framebufferRenderbuffer"
                | "bindVertexArray"
                | "bindVertexArrayOES"
                | "vertexAttribPointer"
                | "vertexAttribIPointer"
                | "vertexAttribDivisor"
                | "vertexAttribDivisorANGLE"
                | "enableVertexAttribArray"
                | "disableVertexAttribArray"
                | "enable"
                | "disable"
                | "viewport"
                | "scissor"
                | "clearColor"
                | "clearDepth"
                | "clearStencil"
                | "clear"
                | "colorMask"
                | "depthMask"
                | "depthFunc"
                | "depthRange"
                | "blendColor"
                | "blendFunc"
                | "blendFuncSeparate"
                | "blendEquation"
                | "blendEquationSeparate"
                | "stencilMask"
                | "stencilMaskSeparate"
                | "stencilFunc"
                | "stencilFuncSeparate"
                | "stencilOp"
                | "stencilOpSeparate"
                | "cullFace"
                | "frontFace"
                | "polygonOffset"
                | "sampleCoverage"
                | "lineWidth"
                | "pixelStorei"
                | "useProgram"
                | "uniform1f"
                | "uniform2f"
                | "uniform3f"
                | "uniform4f"
                | "uniform1i"
                | "uniform2i"
                | "uniform3i"
                | "uniform4i"
                | "uniform1fv"
                | "uniform2fv"
                | "uniform3fv"
                | "uniform4fv"
                | "uniform1iv"
                | "uniform2iv"
                | "uniform3iv"
                | "uniform4iv"
                | "uniformMatrix2fv"
                | "uniformMatrix3fv"
                | "uniformMatrix4fv"
                | "uniform1ui"
                | "uniform2ui"
                | "uniform3ui"
                | "uniform4ui"
                | "uniform1uiv"
                | "uniform2uiv"
                | "uniform3uiv"
                | "uniform4uiv"
                | "uniformMatrix2x3fv"
                | "uniformMatrix2x4fv"
                | "uniformMatrix3x2fv"
                | "uniformMatrix3x4fv"
                | "uniformMatrix4x2fv"
                | "uniformMatrix4x3fv"
                | "drawArrays"
                | "drawElements"
                | "drawArraysInstanced"
                | "drawElementsInstanced"
                | "drawArraysInstancedANGLE"
                | "drawElementsInstancedANGLE"
                | "drawRangeElements"
                | "drawBuffers"
                | "drawBuffersWEBGL"
                | "readBuffer"
                | "beginQuery"
                | "endQuery"
                | "beginTransformFeedback"
                | "endTransformFeedback"
                | "pauseTransformFeedback"
                | "resumeTransformFeedback"
                | "bindTransformFeedback"
                | "bindSampler"
                | "samplerParameteri"
                | "samplerParameterf"
                | "clearBufferfv"
                | "clearBufferiv"
                | "clearBufferuiv"
                | "clearBufferfi"
                | "deleteBuffer"
                | "deleteTexture"
                | "deleteFramebuffer"
                | "deleteRenderbuffer"
                | "deleteShader"
                | "deleteProgram"
                | "deleteVertexArray"
                | "deleteVertexArrayOES"
                | "bridgeError"
                | "compileShader"
                | "attachShader"
                | "detachShader"
                | "linkProgram"
                | "generateMipmap"
                | "renderbufferStorage"
                | "renderbufferStorageMultisample"
                | "texStorage2D"
                | "texStorage3D"
                | "blitFramebuffer"
                | "invalidateFramebuffer"
                | "invalidateSubFramebuffer"
                | "copyBufferSubData"
                | "uniformBlockBinding"
        )
    }

    pub(super) fn push(&mut self, id: u32, source: &str) {
        debug_assert!(!self.full());
        if source.len() > MAX_COMMAND_BYTES {
            self.upload_bytes += source.len();
        }
        self.commands.push((id, Entry::Json(source.into())));
    }

    pub(super) fn push_named(&mut self, id: u32, name: u32, source: &str) {
        debug_assert!(!self.full());
        self.commands.push((id, Entry::Named(name, source.into())));
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    pub(super) fn push_numeric(&mut self, id: u32, command: NumericCommand) {
        debug_assert!(!self.full());
        self.commands.push((id, Entry::Numeric(command)));
    }

    pub(super) fn push_packet(&mut self, packet: Packet) {
        self.packed += packet.len() - 1;
        // Loss of one context skips its commands on the owner, not here.
        self.commands
            .push((packet.contexts()[0], Entry::Packet(packet)));
    }

    pub(super) fn packet_fits(&self, packet: &Packet) -> bool {
        self.len() + packet.len() <= MAX_COMMANDS
    }

    fn len(&self) -> usize {
        self.commands.len() + self.packed
    }

    pub(super) fn full(&self) -> bool {
        self.len() >= MAX_COMMANDS
    }

    pub(super) fn upload_bytes(&self) -> usize {
        self.upload_bytes
    }

    pub(super) fn take(&mut self) -> Vec<(u32, Entry)> {
        self.upload_bytes = 0;
        self.packed = 0;
        std::mem::take(&mut self.commands)
    }

    pub(super) fn remove(&mut self, id: u32) {
        self.commands.retain(|entry| contexts(entry) != [id]);
        self.packed = self
            .commands
            .iter()
            .map(|(_, entry)| match entry {
                Entry::Packet(packet) => packet.len() - 1,
                _ => 0,
            })
            .sum();
        self.upload_bytes = self
            .commands
            .iter()
            .map(|(_, entry)| match entry {
                Entry::Upload(_, bytes) => bytes.len(),
                Entry::Json(source) if source.len() > MAX_COMMAND_BYTES => source.len(),
                _ => 0,
            })
            .sum();
    }

    pub(super) fn clear(&mut self) {
        self.commands.clear();
        self.packed = 0;
        self.upload_bytes = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bounded_canonical_void_operations_are_batch_candidates() {
        for op in [
            "bindBuffer",
            "drawArrays",
            "clear",
            "uniform4f",
            "bridgeError",
            "uniformMatrix4fv",
            "uniformMatrix2x3fv",
            "uniform4uiv",
            "bindSampler",
            "samplerParameterf",
            "clearBufferfv",
        ] {
            assert!(Pending::candidate(&format!(
                r#"{{"op":"{op}","i":[],"f":[],"text":""}}"#
            )));
        }
        for source in [
            r#"{"op":"getError"}"#,
            r#"{"op":"createBuffer"}"#,
            r#"{"op":"finish"}"#,
            r#"{"op":"fenceSync"}"#,
            r#"{"op":"getQueryParameter"}"#,
            r#"{"op":"readPixels"}"#,
            r#"{"op":"getBufferSubData"}"#,
            r#"{"op":"enableExtension"}"#,
            r#"{"op":"getShaderParameter"}"#,
            r#"{"op":"clearSuffix"}"#,
            r#"{"op":"clear"suffix:0}"#,
            r#"{"i":[],"op":"clear"}"#,
            r#"{"op": "clear"}"#,
            r#"{"op":"getError","text":"clear"}"#,
        ] {
            assert!(!Pending::candidate(source), "{source}");
        }
        let too_large = format!(
            r#"{{"op":"clear","text":"{}"}}"#,
            "x".repeat(MAX_COMMAND_BYTES)
        );
        assert!(!Pending::candidate(&too_large));
    }

    #[test]
    fn queue_bounds_order_and_context_retirement_are_independent() {
        let mut queue = Pending::default();
        for index in 0..MAX_COMMANDS {
            queue.push(
                (index % 2) as u32 + 1,
                &format!(r#"{{"op":"clear","i":[{index}]}}"#),
            );
            assert_eq!(queue.full(), index + 1 == MAX_COMMANDS);
        }
        queue.remove(1);
        let taken = queue.take();
        assert_eq!(taken.len(), MAX_COMMANDS / 2);
        for (index, (id, command)) in taken.iter().enumerate() {
            assert_eq!(*id, 2);
            let Entry::Json(command) = command else {
                panic!("JSON entry")
            };
            assert_eq!(
                *command,
                format!(r#"{{"op":"clear","i":[{}]}}"#, index * 2 + 1)
            );
        }
        assert!(!queue.full());
        queue.push(3, r#"{"op":"clear"}"#);
        queue.clear();
        assert!(queue.take().is_empty());
    }
}
