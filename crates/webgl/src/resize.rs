//! Drawing-buffer resize does not recreate author objects or change the viewport.
use super::{Command, Result, Surface, WebGl, gl};
use serde_json::Value;
impl WebGl {
    pub(super) fn resize_canvas(&mut self, c: &Command) -> Result<Value> {
        let requested = (c.u(0)?.max(1), c.u(1)?.max(1));
        if requested == (self.surface.width, self.surface.height) {
            return self.resize(c);
        }
        let available = self.resource_limit.saturating_sub(self.resource_bytes);
        let extent = super::drawing_buffer_extent::admitted(
            requested.0,
            requested.1,
            self.options,
            available,
        );
        let (width, height) = match extent {
            Some(extent) => extent,
            // With no room for overlapping storage, a smaller existing buffer
            // can still satisfy a larger canvas request. Clear it on every
            // assignment; never expose pixels from the old canvas bitmap.
            None if self.surface.width <= requested.0 && self.surface.height <= requested.1 => {
                (self.surface.width, self.surface.height)
            }
            None => return Err(gl::OUT_OF_MEMORY),
        };
        let resize = Command {
            op: "resize".into(),
            i: vec![width.into(), height.into()],
            f: vec![],
            text: String::new(),
        };
        self.resize(&resize)
    }

    pub(super) fn resize(&mut self, c: &Command) -> Result<Value> {
        self.readback_cache.invalidate();
        let width = c.u(0)?.max(1);
        let height = c.u(1)?.max(1);
        if width > 4096 || height > 4096 || u64::from(width) * u64::from(height) > 4 * 1024 * 1024 {
            return Err(gl::OUT_OF_MEMORY);
        }
        if width == self.surface.width && height == self.surface.height {
            // Assigning an unchanged canvas dimension still resets its bitmap,
            // but need not allocate overlapping native attachments. Preserve
            // author GL state while performing the mandatory default clear.
            self.clear_default_surface();
            self.driver_result()?;
            self.surface.presentation_dirty = true;
            return Ok(Value::Null);
        }
        let next_bytes =
            Surface::allocation_bytes(width, height, self.options).ok_or(gl::OUT_OF_MEMORY)?;
        // Private attachments cannot be referenced by author objects. They are really
        // destroyed on replacement, so unlike author-resource high-water accounting their
        // storage may be reclaimed. Admit the temporary overlap before allocation.
        self.admit_storage_growth(next_bytes)?;
        let previous_surface = self.surface.framebuffer;
        let author = AuthorState::capture(self.options.api);
        // Newly allocated surfaces are zero-initialized by ANGLE even with author masks or
        // scissor enabled. Surface::new's explicit clear is redundant in that case.
        let new = Surface::new(width, height, self.options, self.core.as_ref());
        author.restore();
        let allocated = new.is_ok();
        if let Ok(surface) = new {
            self.replace_surface(surface, next_bytes)?;
        }
        self.rebind_framebuffers(author.read_framebuffer as u32, previous_surface)?;
        if !allocated {
            return Err(gl::OUT_OF_MEMORY);
        }
        self.driver_reply()
    }

    fn replace_surface(&mut self, surface: Surface, next_bytes: usize) -> Result<()> {
        let previous_bytes = self.surface.bytes();
        self.surface.destroy();
        self.surface = surface;
        self.resource_bytes = self.resource_bytes - previous_bytes + next_bytes;
        self.clear_default_surface();
        if self.options.api == super::ApiVersion::Two && self.default_read_buffer == gl::NONE {
            unsafe {
                (self.core.as_ref().ok_or(gl::INVALID_OPERATION)?.read_buffer)(gl::NONE);
            }
        }
        Ok(())
    }

    /// Bind what the author had bound; the default surface may be another one now.
    fn rebind_framebuffers(&self, read: u32, previous_surface: u32) -> Result<()> {
        let binding = if self.framebuffer == 0 {
            self.surface.framebuffer
        } else {
            self.objects
                .get(self.framebuffer, super::Kind::Framebuffer)?
                .native
        };
        unsafe {
            if self.options.api == super::ApiVersion::Two {
                gl::BindFramebuffer(super::framebuffer_guard::DRAW, binding);
                gl::BindFramebuffer(
                    super::framebuffer_guard::READ,
                    if read == previous_surface {
                        self.surface.framebuffer
                    } else {
                        read
                    },
                );
            } else {
                gl::BindFramebuffer(gl::FRAMEBUFFER, binding);
            }
        }
        Ok(())
    }
}

/// Driver state that allocating a surface changes.
#[derive(Default)]
struct AuthorState {
    viewport: [i32; 4],
    clear: [f32; 4],
    texture: i32,
    renderbuffer: i32,
    /// Restored apart from the others, since it may be the replaced surface.
    read_framebuffer: i32,
}

impl AuthorState {
    fn capture(api: super::ApiVersion) -> Self {
        let mut state = Self::default();
        unsafe {
            gl::GetIntegerv(gl::VIEWPORT, state.viewport.as_mut_ptr());
            gl::GetFloatv(gl::COLOR_CLEAR_VALUE, state.clear.as_mut_ptr());
            gl::GetIntegerv(gl::TEXTURE_BINDING_2D, &mut state.texture);
            gl::GetIntegerv(gl::RENDERBUFFER_BINDING, &mut state.renderbuffer);
            if api == super::ApiVersion::Two {
                gl::GetIntegerv(
                    super::framebuffer_guard::READ_BINDING,
                    &mut state.read_framebuffer,
                );
            }
        }
        state
    }

    fn restore(&self) {
        let [x, y, width, height] = self.viewport;
        let [red, green, blue, alpha] = self.clear;
        unsafe {
            gl::Viewport(x, y, width, height);
            gl::ClearColor(red, green, blue, alpha);
            gl::BindTexture(gl::TEXTURE_2D, self.texture as u32);
            gl::BindRenderbuffer(gl::RENDERBUFFER, self.renderbuffer as u32);
        }
    }
}
