//! Author framebuffer handles cannot reveal or mutate the private default surface attachments.
use super::{ApiVersion, Command, Kind, Result, WebGl, gl, json};
use serde_json::Value;
const DEPTH_STENCIL: u32 = 0x84f9;
const DEPTH24_STENCIL8: u32 = 0x88f0;

impl WebGl {
    pub(super) fn framebuffer_command(&mut self, c: &Command) -> Result<Value> {
        match c.op.as_str() {
            "bindRenderbuffer" => self.bind_renderbuffer(c),
            "deleteRenderbuffer" => self.delete_renderbuffer(c),
            "getRenderbufferParameter" => self.renderbuffer_parameter(c),
            _ if self.options.api == ApiVersion::Two => self.core_framebuffer_command(c),
            _ => self.legacy_framebuffer_command(c),
        }
    }

    fn core_framebuffer_command(&mut self, c: &Command) -> Result<Value> {
        match c.op.as_str() {
            "bindFramebuffer" => self.core_bind_framebuffer(c),
            "deleteFramebuffer" => self.core_delete_framebuffer(c),
            "renderbufferStorage" => self.core_renderbuffer_storage(c),
            "getFramebufferAttachmentParameter" => self.core_attachment_parameter(c),
            "framebufferTexture2D" | "framebufferRenderbuffer" => {
                self.core_attach_framebuffer(c).map(|()| Value::Null)
            }
            "checkFramebufferStatus" => {
                let status = self.core_framebuffer_status(c.u(0)?)?;
                Ok(json!(status))
            }
            _ => Err(gl::INVALID_OPERATION),
        }
    }

    fn legacy_framebuffer_command(&mut self, c: &Command) -> Result<Value> {
        match c.op.as_str() {
            "bindFramebuffer" => self.bind_framebuffer(c),
            "deleteFramebuffer" => self.delete_framebuffer(c),
            "renderbufferStorage" => self.renderbuffer_storage(c),
            "getFramebufferAttachmentParameter" => self.attachment_parameter(c),
            "framebufferTexture2D" | "framebufferRenderbuffer" => {
                self.attach_framebuffer(c)?;
                self.driver_reply()
            }
            "checkFramebufferStatus" => {
                require_target(c, gl::FRAMEBUFFER)?;
                self.framebuffer_status().map(|status| json!(status))
            }
            _ => Err(gl::INVALID_OPERATION),
        }
    }

    fn bind_framebuffer(&mut self, c: &Command) -> Result<Value> {
        require_target(c, gl::FRAMEBUFFER)?;
        let id = c.u(1)?;
        let native = if id == 0 {
            self.surface.framebuffer
        } else {
            self.objects.get(id, Kind::Framebuffer)?.native
        };
        unsafe {
            gl::BindFramebuffer(gl::FRAMEBUFFER, native);
        }
        self.driver_result()?;
        self.framebuffer = id;
        self.driver_reply()
    }

    fn bind_renderbuffer(&mut self, c: &Command) -> Result<Value> {
        require_target(c, gl::RENDERBUFFER)?;
        let id = c.u(1)?;
        let native = self.objects.bindable_name(id, Kind::Renderbuffer)?;
        unsafe {
            gl::BindRenderbuffer(gl::RENDERBUFFER, native);
        }
        self.driver_result()?;
        self.renderbuffer = id;
        self.driver_reply()
    }

    fn delete_framebuffer(&mut self, c: &Command) -> Result<Value> {
        let id = c.u(0)?;
        if id != 0 && self.framebuffer == id {
            unsafe {
                gl::BindFramebuffer(gl::FRAMEBUFFER, self.surface.framebuffer);
            }
            self.framebuffer = 0;
        }
        self.objects.delete(id, Kind::Framebuffer)?;
        self.driver_reply()
    }

    fn delete_renderbuffer(&mut self, c: &Command) -> Result<Value> {
        let id = c.u(0)?;
        if self.renderbuffer == id {
            self.renderbuffer = 0;
            unsafe {
                gl::BindRenderbuffer(gl::RENDERBUFFER, 0);
            }
        }
        self.detach_current_resource(id, Kind::Renderbuffer)?;
        self.objects.delete(id, Kind::Renderbuffer)?;
        self.driver_reply()
    }

    fn renderbuffer_storage(&mut self, c: &Command) -> Result<Value> {
        require_target(c, gl::RENDERBUFFER)?;
        let format = c.u(1)?;
        let [width, height] = c.signed(2)?;
        let bytes = super::texture_formats::renderbuffer_bytes(format, &self.extensions.textures)?;
        let native_format = if format == DEPTH_STENCIL {
            DEPTH24_STENCIL8
        } else {
            format
        };
        self.define_renderbuffer(format, native_format, [width, height], bytes)?;
        self.driver_reply()
    }

    /// Allocate the bound renderbuffer and remember `format` as its public one.
    pub(super) fn define_renderbuffer(
        &mut self,
        format: u32,
        native_format: u32,
        [width, height]: [i32; 2],
        bytes: usize,
    ) -> Result<()> {
        if !(0..=4096).contains(&width) || !(0..=4096).contains(&height) {
            return Err(gl::INVALID_VALUE);
        }
        let reservation = self.prepare_object_storage(
            self.renderbuffer,
            Kind::Renderbuffer,
            width as usize * height as usize * bytes,
        )?;
        unsafe {
            gl::RenderbufferStorage(gl::RENDERBUFFER, native_format, width, height);
        }
        self.driver_result()?;
        self.commit_object_storage(reservation)?;
        self.objects
            .get_mut(self.renderbuffer, Kind::Renderbuffer)?
            .renderbuffer_format = format;
        Ok(())
    }

    fn renderbuffer_parameter(&mut self, c: &Command) -> Result<Value> {
        require_target(c, gl::RENDERBUFFER)?;
        self.objects.get(self.renderbuffer, Kind::Renderbuffer)?;
        let pname = c.u(1)?;
        if !self.renderbuffer_parameter_allowed(pname) {
            return Err(gl::INVALID_ENUM);
        }
        let mut value = 0;
        unsafe {
            gl::GetRenderbufferParameteriv(gl::RENDERBUFFER, pname, &mut value);
        }
        self.driver_result()?;
        // WebGL1 names the combined format by the unsized token it was given.
        let legacy_format = self.options.api == ApiVersion::One
            && pname == gl::RENDERBUFFER_INTERNAL_FORMAT
            && value == DEPTH24_STENCIL8 as i32;
        Ok(json!(if legacy_format {
            DEPTH_STENCIL as i32
        } else {
            value
        }))
    }

    fn renderbuffer_parameter_allowed(&self, pname: u32) -> bool {
        let samples = self.options.api == ApiVersion::Two && pname == 0x8cab;
        samples
            || [
                gl::RENDERBUFFER_WIDTH,
                gl::RENDERBUFFER_HEIGHT,
                gl::RENDERBUFFER_INTERNAL_FORMAT,
                gl::RENDERBUFFER_RED_SIZE,
                gl::RENDERBUFFER_GREEN_SIZE,
                gl::RENDERBUFFER_BLUE_SIZE,
                gl::RENDERBUFFER_ALPHA_SIZE,
                gl::RENDERBUFFER_DEPTH_SIZE,
                gl::RENDERBUFFER_STENCIL_SIZE,
            ]
            .contains(&pname)
    }
}

/// The first argument must name the only target the command has.
pub(super) fn require_target(c: &Command, target: u32) -> Result<()> {
    if c.u(0)? != target {
        return Err(gl::INVALID_ENUM);
    }
    Ok(())
}
