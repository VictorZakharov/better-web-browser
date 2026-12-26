//! Private native framebuffer blits avoid ANGLE's 2D-to-3D staging-copy path.
//! Non-renderable destinations use bounded real-pixel readback/upload instead.
use super::framebuffer_guard::{DRAW, Direction, FramebufferGuard};
use super::{Kind, MAX_UPLOAD_BYTES, Result, WebGl, gl};

pub(super) struct ScratchFramebuffer(pub u32);
impl ScratchFramebuffer {
    pub(super) fn new() -> Result<Self> {
        let mut scratch = Self(0);
        unsafe {
            gl::GenFramebuffers(1, &mut scratch.0);
        }
        if scratch.0 == 0 {
            return Err(gl::OUT_OF_MEMORY);
        }
        Ok(scratch)
    }
}
impl Drop for ScratchFramebuffer {
    fn drop(&mut self) {
        unsafe {
            gl::DeleteFramebuffers(1, &self.0);
        }
    }
}

struct Scissor(bool);
impl Scissor {
    fn disabled() -> Self {
        let enabled = unsafe { gl::IsEnabled(gl::SCISSOR_TEST) } != 0;
        unsafe {
            gl::Disable(gl::SCISSOR_TEST);
        }
        Self(enabled)
    }
}
impl Drop for Scissor {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                gl::Enable(gl::SCISSOR_TEST);
            }
        }
    }
}

impl WebGl {
    pub(super) fn copy_framebuffer_to_volume(
        &mut self,
        id: u32,
        level: i32,
        offsets: [i32; 3],
        source: [i32; 4],
    ) -> Result<()> {
        let internal = self
            .defined_image(id, (super::texture_targets::VOLUME, level))?
            .internal;
        if matches!(
            internal,
            0x8054 | 0x8815 | 0x881b | 0x8d7d | 0x8d8f | 0x8d77 | 0x8d89 | 0x8d71 | 0x8d83
        ) {
            return self.copy_volume_through_native_conversion(id, level, offsets, source);
        }
        let Some((source, offsets)) =
            super::volume_copy_region::clip(source, offsets, self.volume_copy_read_extent()?)
        else {
            return Ok(());
        };
        if self.reads_volume()? {
            return self.copy_volume_through_gpu_staging(id, level, offsets, source);
        }
        let core = self.core.as_ref().ok_or(gl::INVALID_OPERATION)?;
        let texture = self.objects.name(id, Kind::Texture)?;
        let scratch = ScratchFramebuffer::new()?;
        let _draw = FramebufferGuard::bind(self.options.api, Direction::Draw, scratch.0);
        let _scissor = Scissor::disabled();
        unsafe {
            (core.framebuffer_layer)(DRAW, gl::COLOR_ATTACHMENT0, texture, level, offsets[2]);
        }
        if !self.draw_framebuffer_complete()? {
            // Only renderable destinations can use a framebuffer blit. The
            // conversion fallback uploads the copied region without replacing
            // existing volume storage or synthesizing destination pixels.
            return self.copy_volume_through_native_conversion(id, level, offsets, source);
        }
        let [x, y, width, height] = source;
        let [dx, dy, _] = offsets;
        let right = x.checked_add(width).ok_or(gl::INVALID_VALUE)?;
        let bottom = y.checked_add(height).ok_or(gl::INVALID_VALUE)?;
        self.blit_color([x, y, right, bottom], [dx, dy, dx + width, dy + height])
    }

    /// The pinned D3D11 volume-source blit can AV or lose its device even
    /// when destination storage is distinct. Capture volume reads with
    /// native CopyTexImage2D before blitting from that separate GPU image.
    /// Same-image feedback was rejected by native validation.
    fn reads_volume(&self) -> Result<bool> {
        if self.read_framebuffer == 0 {
            return Ok(false);
        }
        let framebuffer = self.objects.get(self.read_framebuffer, Kind::Framebuffer)?;
        Ok(framebuffer
            .framebuffer_attachments
            .get(&framebuffer.read_buffer)
            .is_some_and(|attachment| {
                attachment.kind == Kind::Texture
                    && attachment.target == super::texture_targets::VOLUME
            }))
    }

    pub(super) fn draw_framebuffer_complete(&mut self) -> Result<bool> {
        self.driver_result()?;
        Ok(unsafe { gl::CheckFramebufferStatus(DRAW) } == gl::FRAMEBUFFER_COMPLETE)
    }

    /// Copy between equal rectangles, given by their corners.
    pub(super) fn blit_color(&mut self, from: [i32; 4], to: [i32; 4]) -> Result<()> {
        let blit = self.core.as_ref().ok_or(gl::INVALID_OPERATION)?.blit;
        let [left, top, right, bottom] = from;
        let [x, y, end_x, end_y] = to;
        unsafe {
            blit(
                left,
                top,
                right,
                bottom,
                x,
                y,
                end_x,
                end_y,
                gl::COLOR_BUFFER_BIT,
                gl::NEAREST,
            );
        }
        self.driver_result()
    }

    /// Whether `bytes` of temporary storage fit beside what the context holds.
    pub(super) fn admit_temporary(&self, bytes: usize) -> Result<()> {
        if bytes > MAX_UPLOAD_BYTES
            || self
                .resource_bytes
                .checked_add(bytes)
                .is_none_or(|total| total > self.resource_limit)
        {
            return Err(gl::OUT_OF_MEMORY);
        }
        Ok(())
    }
}
