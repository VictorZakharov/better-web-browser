//! GLES3 image storage keeps sized formats and immutable extents browser-owned.
use super::core_image_uploads::ImageUpload;
use super::core_texture_formats as formats;
use super::texture_images::{check_image_extent, check_level_count};
use super::{ApiVersion, Command, Kind, Result, WebGl, gl};
use serde_json::Value;

#[derive(Clone, Copy)]
pub(super) struct Image {
    pub internal: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
}

impl WebGl {
    pub(super) fn core_texture_storage(&mut self, c: &Command) -> Result<Value> {
        if self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_OPERATION);
        }
        if super::compressed_formats::format(c.u(2)?).is_ok() {
            return self.compressed_texture_storage(c);
        }
        let target = c.u(0)?;
        let slot = super::textures::texture_slot(target)?;
        let id = self.textures[self.texture_unit][slot];
        self.require_mutable_texture(id)?;
        self.allocate_flat_storage(c, id, target)?;
        Ok(Value::Null)
    }

    fn allocate_flat_storage(&mut self, c: &Command, id: u32, target: u32) -> Result<()> {
        let levels = c.n(1)?;
        let internal = c.u(2)?;
        self.validate_normalized_texture(internal, gl::INVALID_ENUM)?;
        let storage = formats::storage(internal)?;
        let [width, height] = c.signed(3)?;
        check_storage_extent(target, width, height)?;
        check_level_count(levels, width.max(height))?;
        let base = Image::new(internal, [width, height, 1]);
        let images = self.allocate_immutable(id, target, levels, base, storage.bytes)?;
        self.define_immutable(id, levels, images, (storage.base, storage.types[0]))
    }

    pub(super) fn core_texture_upload(
        &mut self,
        c: &Command,
        bytes: Option<&[u8]>,
    ) -> Result<Value> {
        let from_buffer = c.op.ends_with("FromBuffer");
        if !from_buffer {
            self.require_no_unpack_buffer()?;
        }
        let target = c.u(0)?;
        let slot = super::texture_targets::image_slot(target)?;
        let id = self.textures[self.texture_unit][slot];
        self.objects.get(id, Kind::Texture)?;
        let level = c.n(1)?;
        let [width, height] = c.signed(3)?;
        check_image_extent(level, width, height)?;
        let mut upload = ImageUpload {
            command: c,
            bytes,
            from_buffer,
            offset_index: 8,
            id,
            target,
            level,
            internal: 0,
            format: 0,
            kind: 0,
            size: [width, height, 1],
            offset: None,
        };
        self.place_flat_upload(&mut upload)?;
        self.upload_image(&upload)
    }

    /// Settle which image the upload defines or updates, then its pixel format.
    fn place_flat_upload(&self, upload: &mut ImageUpload) -> Result<()> {
        let c = upload.command;
        if c.op.starts_with("texSubImage2D") {
            let image = self.defined_image(upload.id, (upload.target, upload.level))?;
            upload.update(image, [c.n(2)?, c.n(5)?, 0])?;
        } else {
            self.require_mutable_texture(upload.id)?;
            let square = upload.target == gl::TEXTURE_2D || upload.size[0] == upload.size[1];
            if c.n(5)? != 0 || !square {
                return Err(gl::INVALID_VALUE);
            }
            upload.internal = c.u(2)?;
        }
        upload.read_format(6)
    }
}

fn check_storage_extent(target: u32, width: i32, height: i32) -> Result<()> {
    if !(1..=4096).contains(&width)
        || !(1..=4096).contains(&height)
        || target == gl::TEXTURE_CUBE_MAP && width != height
    {
        return Err(gl::INVALID_VALUE);
    }
    Ok(())
}
