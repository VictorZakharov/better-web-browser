//! Bounded WebGL1 texture uploads: no author pointer is ever passed to ANGLE.
use super::core_textures::Image;
use super::texture_formats::PixelFormat;
use super::texture_images::{ImageKey, check_image_extent};
use super::textures::pixel_size;
use super::{Command, Kind, MAX_UPLOAD_BYTES, Result, WebGl, gl};
use serde_json::Value;
use std::ptr;

struct LegacyUpload {
    id: u32,
    key: ImageKey,
    width: i32,
    height: i32,
    format: u32,
    kind: u32,
    /// The place in an existing image; `None` defines a new one.
    offset: Option<[i32; 2]>,
}

impl WebGl {
    pub(super) fn legacy_texture_upload(
        &mut self,
        c: &Command,
        bytes: Option<&[u8]>,
    ) -> Result<Value> {
        let mut upload = self.legacy_upload_request(c)?;
        let pixel = super::texture_formats::texture_format(
            upload.format,
            upload.kind,
            &self.extensions.textures,
        )?;
        super::depth_textures::validate_upload(c, bytes)?;
        let size = upload.source_bytes(pixel, bytes)?;
        let reservation = if c.op == "texSubImage2D" {
            self.check_legacy_update(&upload, bytes)?;
            upload.offset = Some([c.n(2)?, c.n(5)?]);
            None
        } else {
            check_legacy_definition(c, upload.format)?;
            let texels = upload.width as usize * upload.height as usize;
            let storage = (texels * pixel.storage_bytes).max(size);
            Some(self.prepare_texture_storage(upload.id, vec![(upload.key, storage)])?)
        };
        upload.send(bytes);
        self.driver_result()?;
        if let Some(reservation) = reservation {
            self.commit_texture_storage(reservation)?;
            let image = Image::new(upload.format, [upload.width, upload.height, 1]);
            self.define_image(upload.id, upload.key, image, (upload.format, upload.kind))?;
        }
        Ok(Value::Null)
    }

    fn legacy_upload_request(&self, c: &Command) -> Result<LegacyUpload> {
        let target = c.u(0)?;
        let slot = super::texture_targets::image_slot(target)?;
        let id = self.textures[self.texture_unit][slot];
        self.objects.get(id, Kind::Texture)?;
        let level = c.n(1)?;
        let [width, height] = c.signed(3)?;
        let [format, kind] = c.unsigned(6)?;
        check_image_extent(level, width, height)?;
        if slot == 1 && width != height {
            return Err(gl::INVALID_VALUE);
        }
        Ok(LegacyUpload {
            id,
            key: (target, level),
            width,
            height,
            format,
            kind,
            offset: None,
        })
    }

    fn check_legacy_update(&self, upload: &LegacyUpload, bytes: Option<&[u8]>) -> Result<()> {
        let object = self.objects.get(upload.id, Kind::Texture)?;
        if object.texture_images.get(&upload.key) != Some(&(upload.format, upload.kind)) {
            // GLES3 permits conversions that WebGL1's same-format/type upload
            // contract does not. Preserve the public image definition boundary.
            return Err(gl::INVALID_OPERATION);
        }
        if bytes.is_none() {
            return Err(gl::INVALID_VALUE);
        }
        Ok(())
    }
}

fn check_legacy_definition(c: &Command, format: u32) -> Result<()> {
    if c.n(5)? != 0 {
        return Err(gl::INVALID_VALUE);
    }
    if c.u(2)? != format {
        return Err(gl::INVALID_OPERATION);
    }
    Ok(())
}

impl LegacyUpload {
    fn source_bytes(&self, pixel: PixelFormat, bytes: Option<&[u8]>) -> Result<usize> {
        let mut alignment = 0;
        unsafe {
            gl::GetIntegerv(gl::UNPACK_ALIGNMENT, &mut alignment);
        }
        let size = pixel_size(
            self.width as usize,
            self.height as usize,
            pixel.upload_bytes,
            alignment as usize,
        )?;
        if size > MAX_UPLOAD_BYTES {
            return Err(gl::OUT_OF_MEMORY);
        }
        if bytes.is_some_and(|b| b.len() < size) {
            return Err(gl::INVALID_OPERATION);
        }
        Ok(size)
    }

    fn send(&self, bytes: Option<&[u8]>) {
        let (target, level) = self.key;
        let (width, height) = (self.width, self.height);
        let pointer = bytes.map_or(ptr::null(), |b| b.as_ptr().cast());
        // Preserve GLES2 extension tokens; floating RGBA32F allocation uses
        // ANGLE's sized color-buffer extension internal format.
        let (internal, format, kind) =
            super::texture_formats::native_format(self.format, self.kind);
        // SAFETY: `source_bytes` bounded what the driver reads from the owned bytes.
        unsafe {
            if let Some([x, y]) = self.offset {
                gl::TexSubImage2D(target, level, x, y, width, height, format, kind, pointer);
            } else {
                let internal = internal as i32;
                gl::TexImage2D(
                    target, level, internal, width, height, 0, format, kind, pointer,
                );
            }
        }
    }
}
