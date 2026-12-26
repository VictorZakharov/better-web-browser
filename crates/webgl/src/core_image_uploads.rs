//! The part of a GLES3 upload that flat images, volumes and arrays share.
use super::core_texture_formats as formats;
use super::core_textures::Image;
use super::pixel_buffer_guard::{Direction as BufferDirection, PixelBufferGuard};
use super::pixel_layout::{Direction, Store};
use super::texture_targets::is_layered;
use super::{Command, MAX_UPLOAD_BYTES, Result, WebGl, gl};
use serde_json::Value;
use std::ffi::c_void;

/// One image definition or update, from CPU bytes or the bound unpack buffer.
pub(super) struct ImageUpload<'a> {
    pub command: &'a Command,
    pub bytes: Option<&'a [u8]>,
    pub from_buffer: bool,
    /// The command argument that holds the offset into the unpack buffer.
    pub offset_index: usize,
    pub id: u32,
    pub target: u32,
    pub level: i32,
    pub internal: u32,
    pub format: u32,
    pub kind: u32,
    pub size: [i32; 3],
    /// The place in an existing image; `None` defines a new one.
    pub offset: Option<[i32; 3]>,
}

impl ImageUpload<'_> {
    fn without_source(&self) -> bool {
        self.bytes.is_none() && !self.from_buffer
    }

    /// Update `image` at `offset`, which needs a source and room for it.
    pub(super) fn update(&mut self, image: Image, offset: [i32; 3]) -> Result<()> {
        if self.without_source() || !image.contains(offset, self.size) {
            return Err(gl::INVALID_VALUE);
        }
        self.internal = image.internal;
        self.offset = Some(offset);
        Ok(())
    }

    /// Read the pixel format and type arguments, starting at `index`.
    pub(super) fn read_format(&mut self, index: usize) -> Result<()> {
        [self.format, self.kind] = self.command.unsigned(index)?;
        if self.kind == 0x8dad && self.bytes.is_some() && !self.from_buffer {
            // WebGL2 permits FLOAT_32_UNSIGNED_INT_24_8_REV only with null CPU data.
            return Err(gl::INVALID_OPERATION);
        }
        Ok(())
    }
}

impl WebGl {
    pub(super) fn upload_image(&mut self, upload: &ImageUpload) -> Result<Value> {
        let &ImageUpload {
            command,
            from_buffer,
            offset_index,
            internal,
            kind,
            ..
        } = upload;
        self.validate_normalized_texture(internal, gl::INVALID_VALUE)?;
        let (texel_bytes, storage_bytes) = formats::upload(internal, upload.format, kind)?;
        let size = self.checked_source_bytes(upload, texel_bytes)?;
        let pointer =
            self.unpack_pointer(command, upload.bytes, from_buffer, offset_index, size, kind)?;
        let owned =
            self.normalized_unpack_bytes(command, internal, from_buffer, offset_index, size)?;
        let _unpack = owned
            .as_ref()
            .map(|_| PixelBufferGuard::unbind(self.options.api, BufferDirection::Unpack));
        let pointer = owned
            .as_ref()
            .map_or(pointer, |bytes| bytes.as_ptr().cast());
        let reservation = self.reserve_upload(upload, storage_bytes)?;
        self.validate_normalized_unpack_workspace(
            owned.as_deref(),
            reservation
                .as_ref()
                .map_or(self.resource_bytes, |value| value.counter()),
        )?;
        self.native_upload(upload, pointer)?;
        self.driver_result()?;
        self.define_upload(upload, reservation)
    }

    /// Bytes the driver will read, including every skipped row/image and padding.
    fn checked_source_bytes(&self, upload: &ImageUpload, texel_bytes: usize) -> Result<usize> {
        if upload.without_source() {
            return Ok(0);
        }
        let [width, height, depth] = upload.size.map(|side| side as usize);
        let size = Store::native(self.options.api, Direction::Unpack)?
            .layout(width, height, depth, texel_bytes, is_layered(upload.target))?
            .size;
        if upload.bytes.is_some_and(|data| data.len() < size) {
            return Err(gl::INVALID_OPERATION);
        }
        if size > MAX_UPLOAD_BYTES {
            return Err(gl::OUT_OF_MEMORY);
        }
        Ok(size)
    }

    fn reserve_upload(
        &self,
        upload: &ImageUpload,
        storage_bytes: usize,
    ) -> Result<Option<super::texture_allocations::Reservation>> {
        if upload.offset.is_some() {
            return Ok(None);
        }
        let allocation = Image::new(upload.internal, upload.size).texels() * storage_bytes;
        let key = (upload.target, upload.level);
        self.prepare_texture_storage(upload.id, vec![(key, allocation)])
            .map(Some)
    }

    /// CPU pointers and PBO offsets reach distinct, validated overloads.
    fn native_upload(&self, upload: &ImageUpload, pointer: *const c_void) -> Result<()> {
        let &ImageUpload {
            target,
            level,
            internal,
            format,
            kind,
            size: [width, height, depth],
            ..
        } = upload;
        let internal = internal as i32;
        let core = self.core.as_ref().ok_or(gl::INVALID_OPERATION)?;
        unsafe {
            match (is_layered(target), upload.offset) {
                (false, Some([x, y, _])) => {
                    gl::TexSubImage2D(target, level, x, y, width, height, format, kind, pointer)
                }
                (false, None) => gl::TexImage2D(
                    target, level, internal, width, height, 0, format, kind, pointer,
                ),
                (true, Some([x, y, z])) => (core.texture_sub_image_3d)(
                    target, level, x, y, z, width, height, depth, format, kind, pointer,
                ),
                (true, None) => (core.texture_image_3d)(
                    target, level, internal, width, height, depth, 0, format, kind, pointer,
                ),
            }
        }
        Ok(())
    }

    /// Charge and record a new image; an update keeps the existing definition.
    fn define_upload(
        &mut self,
        upload: &ImageUpload,
        reservation: Option<super::texture_allocations::Reservation>,
    ) -> Result<Value> {
        let Some(reservation) = reservation else {
            return Ok(Value::Null);
        };
        self.commit_texture_storage(reservation)?;
        let image = Image::new(upload.internal, upload.size);
        if upload.without_source() && is_layered(upload.target) {
            self.initialize_volume(upload.target, upload.level, image)?;
        }
        let key = (upload.target, upload.level);
        self.define_image(upload.id, key, image, (upload.format, upload.kind))?;
        Ok(Value::Null)
    }
}
