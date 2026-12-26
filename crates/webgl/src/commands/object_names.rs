//! Creation, deletion and predicates of the objects both WebGL versions share.
use super::*;
use crate::Kind;

impl WebGl {
    pub(super) fn dispatch_object_names(&mut self, c: &Command) -> Option<Result<Value>> {
        Some(match c.op.as_str() {
            "createBuffer" | "createTexture" | "createFramebuffer" | "createRenderbuffer"
            | "createProgram" | "createShader" => self.create_object(c),
            "deleteBuffer" => c.u(0).and_then(|id| self.delete_buffer(id)),
            "deleteShader" => self.delete_compiled_object(c, Kind::Shader),
            "deleteProgram" => self.delete_compiled_object(c, Kind::Program),
            "isBuffer" | "isTexture" | "isFramebuffer" | "isRenderbuffer" | "isShader"
            | "isProgram" => self.object_query(c),
            _ => return None,
        })
    }

    fn create_object(&mut self, c: &Command) -> Result<Value> {
        let (kind, native) = match c.op.as_str() {
            "createBuffer" => (Kind::Buffer, generated(gl::GenBuffers)),
            "createTexture" => (Kind::Texture, generated(gl::GenTextures)),
            "createFramebuffer" => (Kind::Framebuffer, generated(gl::GenFramebuffers)),
            "createRenderbuffer" => (Kind::Renderbuffer, generated(gl::GenRenderbuffers)),
            "createProgram" => (Kind::Program, unsafe { gl::CreateProgram() }),
            _ => {
                let stage = c.u(0)?;
                if ![gl::VERTEX_SHADER, gl::FRAGMENT_SHADER].contains(&stage) {
                    return Err(gl::INVALID_ENUM);
                }
                (Kind::Shader, unsafe { gl::CreateShader(stage) })
            }
        };
        self.adopt_object(kind, native).map(|id| json!(id))
    }

    /// Give a new driver object its browser name, or delete it when none is left.
    pub(crate) fn adopt_object(&mut self, kind: Kind, native: u32) -> Result<u32> {
        self.driver_result()?;
        // Allocation of the public name can fail independently of driver allocation.
        self.objects.insert(kind, native).inspect_err(|_| {
            // SAFETY: this context made the object just now, and nothing else names it.
            unsafe { crate::objects::delete_native(kind, native, self.options.api) }
        })
    }

    fn delete_compiled_object(&mut self, c: &Command, kind: Kind) -> Result<Value> {
        self.objects.delete(c.u(0)?, kind)?;
        self.driver_reply()
    }
}

fn generated(generate: unsafe extern "system" fn(i32, *mut u32)) -> u32 {
    let mut native = 0;
    // SAFETY: a GL name generator, and room for the one name it writes.
    unsafe { generate(1, &mut native) };
    native
}
