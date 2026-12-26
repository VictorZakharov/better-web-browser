//! Bounded GLES3 volume/array storage and owned CPU upload overloads.
use super::core_image_uploads::ImageUpload;
use super::core_texture_formats as formats;
use super::core_textures::Image;
use super::texture_images::check_level_count;
use super::texture_targets::{VOLUME, is_layered};
use super::{ApiVersion, Command, Kind, Result, WebGl, gl};
use serde_json::Value;

impl WebGl {
    pub(super) fn volume_texture_command(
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
        let slot = self.texture_slot(target)?;
        let id = self.textures[self.texture_unit][slot];
        self.objects.get(id, Kind::Texture)?;
        if c.op == "texStorage3D" {
            return self.volume_storage(c, id);
        }
        self.volume_upload(c, bytes, id, target)
    }

    fn volume_upload(
        &mut self,
        c: &Command,
        bytes: Option<&[u8]>,
        id: u32,
        target: u32,
    ) -> Result<Value> {
        let from_buffer = c.op.ends_with("FromBuffer");
        if !from_buffer {
            self.require_no_unpack_buffer()?;
        }
        let level = c.n(1)?;
        if !(0..=12).contains(&level) {
            return Err(gl::INVALID_VALUE);
        }
        let sub = c.op.starts_with("texSubImage3D");
        let size = c.signed(if sub { 5 } else { 3 })?;
        check_dimensions(target, size)?;
        let mut upload = ImageUpload {
            command: c,
            bytes,
            from_buffer,
            offset_index: if sub { 10 } else { 9 },
            id,
            target,
            level,
            internal: 0,
            format: 0,
            kind: 0,
            size,
            offset: None,
        };
        self.place_volume_upload(&mut upload, sub)?;
        self.upload_image(&upload)
    }

    /// Settle the pixel format, then which image the upload defines or updates.
    fn place_volume_upload(&self, upload: &mut ImageUpload, sub: bool) -> Result<()> {
        let c = upload.command;
        upload.read_format(if sub { 8 } else { 7 })?;
        if sub {
            let image = self.defined_image(upload.id, (upload.target, upload.level))?;
            return upload.update(image, c.signed(2)?);
        }
        self.require_mutable_texture(upload.id)?;
        if c.n(6)? != 0 {
            return Err(gl::INVALID_VALUE);
        }
        upload.internal = c.u(2)?;
        Ok(())
    }

    fn volume_storage(&mut self, c: &Command, id: u32) -> Result<Value> {
        if super::compressed_formats::format(c.u(2)?).is_ok() {
            return self.compressed_texture_storage(c);
        }
        let target = c.u(0)?;
        self.require_mutable_texture(id)?;
        let levels = c.n(1)?;
        let internal = c.u(2)?;
        self.validate_normalized_texture(internal, gl::INVALID_ENUM)?;
        let storage = formats::storage(internal)?;
        let size = c.signed(3)?;
        check_volume_storage(target, levels, size)?;
        let base = Image::new(internal, size);
        let images = self.allocate_immutable(id, target, levels, base, storage.bytes)?;
        for ((_, level), image) in &images {
            self.initialize_volume(target, *level, *image)?;
        }
        self.define_immutable(id, levels, images, (storage.base, storage.types[0]))?;
        Ok(Value::Null)
    }
}

fn check_volume_storage(target: u32, levels: i32, size: [i32; 3]) -> Result<()> {
    check_dimensions(target, size)?;
    if size.iter().any(|side| *side < 1) {
        return Err(gl::INVALID_VALUE);
    }
    let [width, height, depth] = size;
    let largest = if target == VOLUME {
        width.max(height).max(depth)
    } else {
        width.max(height)
    };
    check_level_count(levels, largest)
}

fn check_dimensions(target: u32, [width, height, depth]: [i32; 3]) -> Result<()> {
    let max_dimension = 4096;
    let max_depth = if target == VOLUME { 4096 } else { 256 };
    if !(0..=max_dimension).contains(&width)
        || !(0..=max_dimension).contains(&height)
        || !(0..=max_depth).contains(&depth)
    {
        return Err(gl::INVALID_VALUE);
    }
    Ok(())
}
