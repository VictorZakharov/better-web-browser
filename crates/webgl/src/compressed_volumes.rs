//! Checked owned BC array slices and distinct native buffer-offset overloads.
use super::compressed_textures::CompressedUpload;
use super::texture_targets::{VOLUME, is_layered};
use super::{ApiVersion, Command, Kind, MAX_UPLOAD_BYTES, Result, WebGl, gl};
use serde_json::Value;

impl WebGl {
    pub(super) fn compressed_volume_command(
        &mut self,
        c: &Command,
        bytes: Option<&[u8]>,
    ) -> Result<Value> {
        if self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_OPERATION);
        }
        let target = c.u(0)?;
        if !is_layered(target) {
            return Err(gl::INVALID_ENUM);
        }
        let sub = c.op.starts_with("compressedTexSub");
        if !c.op.ends_with("FromBuffer") {
            self.require_no_unpack_buffer()?;
        }
        let upload = self.compressed_volume_request(c, bytes, target, sub)?;
        self.objects.get(upload.id, Kind::Texture)?;
        if sub {
            return self.update_compressed_image(&upload);
        }
        self.require_mutable_texture(upload.id)?;
        if c.n(6)? != 0 {
            return Err(gl::INVALID_VALUE);
        }
        self.define_compressed_image(&upload)
    }

    fn compressed_volume_request<'a>(
        &self,
        c: &'a Command,
        bytes: Option<&'a [u8]>,
        target: u32,
        sub: bool,
    ) -> Result<CompressedUpload<'a>> {
        let level = c.n(1)?;
        let size = compressed_volume_extent(c, level, if sub { 5 } else { 3 })?;
        let internal = c.u(if sub { 8 } else { 2 })?;
        let format = self.admitted_compressed_format(internal)?;
        // The block formats define array slices, not volumes.
        if target == VOLUME {
            return Err(gl::INVALID_OPERATION);
        }
        let expected = format
            .byte_size(size[0] as u32, size[1] as u32)?
            .checked_mul(size[2] as usize)
            .ok_or(gl::OUT_OF_MEMORY)?;
        if expected > MAX_UPLOAD_BYTES {
            return Err(gl::INVALID_VALUE);
        }
        Ok(CompressedUpload {
            command: c,
            bytes,
            id: self.textures[self.texture_unit][3],
            target,
            level,
            size,
            internal,
            format,
            expected,
            size_index: if sub { 9 } else { 7 },
        })
    }
}

/// Width, height and layer count at `index`, within what the level can hold.
fn compressed_volume_extent(c: &Command, level: i32, index: usize) -> Result<[i32; 3]> {
    if !(0..=12).contains(&level) {
        return Err(gl::INVALID_VALUE);
    }
    let size @ [width, height, depth] = c.signed(index)?;
    if !(0..=(4096 >> level)).contains(&width)
        || !(0..=(4096 >> level)).contains(&height)
        || !(0..=256).contains(&depth)
    {
        return Err(gl::INVALID_VALUE);
    }
    Ok(size)
}
