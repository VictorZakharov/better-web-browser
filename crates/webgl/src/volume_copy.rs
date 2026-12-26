//! GLES3 framebuffer copies update one existing volume/array slice.
//! https://registry.khronos.org/webgl/specs/latest/2.0/#3.7.6
use super::texture_targets::{VOLUME, is_layered};
use super::{ApiVersion, Command, Result, WebGl, gl};
use serde_json::Value;

/// A framebuffer region and the slice of a volume or array that receives it.
struct SliceCopy {
    id: u32,
    target: u32,
    level: i32,
    offset: [i32; 3],
    source: [i32; 4],
}

impl WebGl {
    pub(super) fn copy_volume_texture(&mut self, c: &Command) -> Result<Value> {
        if self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_OPERATION);
        }
        let copy = self.slice_copy(c)?;
        self.validate_read_framebuffer()?;
        if copy.target == VOLUME {
            return self.copy_volume_slice(&copy);
        }
        // Read-buffer selection, integer/normalized format compatibility,
        // multisample prohibition and feedback loops remain ANGLE validation.
        // This is a GPU copy: author pack/unpack state and PBOs are irrelevant.
        self.native_slice_copy(&copy, copy.source)?;
        Ok(Value::Null)
    }

    fn slice_copy(&self, c: &Command) -> Result<SliceCopy> {
        let target = c.u(0)?;
        if !is_layered(target) {
            return Err(gl::INVALID_ENUM);
        }
        let level = c.n(1)?;
        if !(0..=12).contains(&level) {
            return Err(gl::INVALID_VALUE);
        }
        let slot = self.texture_slot(target)?;
        let id = self.textures[self.texture_unit][slot];
        let image = self.defined_image(id, (target, level))?;
        let offset = c.signed(2)?;
        let source @ [_, _, width, height] = c.signed(5)?;
        if !image.contains(offset, [width, height, 1]) {
            return Err(gl::INVALID_VALUE);
        }
        if super::compressed_formats::format(image.internal).is_ok() {
            return Err(gl::INVALID_OPERATION);
        }
        Ok(SliceCopy {
            id,
            target,
            level,
            offset,
            source,
        })
    }

    fn copy_volume_slice(&mut self, copy: &SliceCopy) -> Result<Value> {
        let [x, y, width, height] = copy.source;
        x.checked_add(width).ok_or(gl::INVALID_VALUE)?;
        y.checked_add(height).ok_or(gl::INVALID_VALUE)?;
        // Reuse ANGLE's complete CopyTexSubImage format/read-route/MSAA/
        // feedback validation without entering its corrupting staging path.
        // The pinned ValidateES3CopyTexImageParametersBase checks all those
        // contracts BEFORE returning false for zero extent, without an error
        // or a driver copy. Browser bounds above validate the real extent.
        self.native_slice_copy(copy, [x, y, 0, 0])?;
        if width != 0 && height != 0 {
            self.copy_framebuffer_to_volume(copy.id, copy.level, copy.offset, copy.source)?;
        }
        Ok(Value::Null)
    }

    fn native_slice_copy(&mut self, copy: &SliceCopy, source: [i32; 4]) -> Result<()> {
        let function = self
            .core
            .as_ref()
            .ok_or(gl::INVALID_OPERATION)?
            .copy_texture_sub_image_3d;
        let [dx, dy, dz] = copy.offset;
        let [x, y, width, height] = source;
        unsafe {
            function(copy.target, copy.level, dx, dy, dz, x, y, width, height);
        }
        self.driver_result()
    }
}
