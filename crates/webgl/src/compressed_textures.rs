//! Bounded owned block uploads reuse ANGLE's decoder/native BC storage.
use super::core_textures::Image;
use super::texture_targets::is_layered;
use super::{Command, Kind, MAX_UPLOAD_BYTES, Result, WebGl, gl};
use serde_json::Value;
use std::ffi::c_void;

/// One upload of compressed blocks into a flat image or a layered one.
pub(super) struct CompressedUpload<'a> {
    pub command: &'a Command,
    pub bytes: Option<&'a [u8]>,
    pub id: u32,
    pub target: u32,
    pub level: i32,
    pub size: [i32; 3],
    pub internal: u32,
    pub format: super::compressed_formats::Format,
    /// The byte size of all blocks.
    pub expected: usize,
    /// The command argument that repeats the byte size for an unpack buffer.
    pub size_index: usize,
}

impl WebGl {
    pub(super) fn compressed_texture_command(
        &mut self,
        c: &Command,
        bytes: Option<&[u8]>,
    ) -> Result<Value> {
        let sub = c.op.starts_with("compressedTexSubImage2D");
        let from_buffer = c.op.ends_with("FromBuffer");
        if from_buffer && self.options.api != super::ApiVersion::Two {
            return Err(gl::INVALID_OPERATION);
        }
        let target = c.u(0)?;
        let slot = super::texture_targets::image_slot(target)?;
        let level = c.n(1)?;
        let [width, height] = compressed_extent(c, level, if sub { 4 } else { 3 })?;
        let internal = c.u(if sub { 6 } else { 2 })?;
        let format = self.admitted_compressed_format(internal)?;
        let expected = format.byte_size(width as u32, height as u32)?;
        let upload = CompressedUpload {
            command: c,
            bytes,
            id: self.textures[self.texture_unit][slot],
            target,
            level,
            size: [width, height, 1],
            internal,
            format,
            expected,
            size_index: if sub { 7 } else { 6 },
        };
        self.flat_compressed_upload(&upload, sub, from_buffer)
    }

    fn flat_compressed_upload(
        &mut self,
        upload: &CompressedUpload,
        sub: bool,
        from_buffer: bool,
    ) -> Result<Value> {
        if upload.expected > MAX_UPLOAD_BYTES {
            return Err(gl::INVALID_VALUE);
        }
        // CPU overloads must not let an owned pointer be interpreted as an
        // offset into an author's unpack buffer, even for a zero-byte image.
        if !from_buffer {
            self.require_no_unpack_buffer()?;
        }
        self.objects.get(upload.id, Kind::Texture)?;
        if sub {
            return self.update_compressed_image(upload);
        }
        let square = upload.target == gl::TEXTURE_2D || upload.size[0] == upload.size[1];
        if upload.command.n(5)? != 0 || !square {
            return Err(gl::INVALID_VALUE);
        }
        self.require_mutable_texture(upload.id)?;
        self.define_compressed_image(upload)
    }

    pub(super) fn update_compressed_image(&mut self, upload: &CompressedUpload) -> Result<Value> {
        let image = self.defined_image(upload.id, (upload.target, upload.level))?;
        if image.internal != upload.internal {
            return Err(gl::INVALID_OPERATION);
        }
        // A mismatched allocated format is INVALID_OPERATION even when
        // the same payload has a different footprint in the new format.
        let pointer = self.compressed_pointer(upload)?;
        let [width, height, depth] = upload.size;
        let [x, y] = upload.command.signed(2)?;
        let z = if is_layered(upload.target) {
            upload.command.n(4)?
        } else {
            0
        };
        if [x, y, z].iter().any(|offset| *offset < 0)
            || z as u64 + depth as u64 > image.depth as u64
        {
            return Err(gl::INVALID_VALUE);
        }
        upload.format.subregion(
            (image.width, image.height),
            (x as u32, y as u32),
            (width as u32, height as u32),
        )?;
        self.native_compressed_update(upload, [x, y, z], pointer)?;
        self.driver_reply()
    }

    fn native_compressed_update(
        &self,
        upload: &CompressedUpload,
        [x, y, z]: [i32; 3],
        pointer: *const c_void,
    ) -> Result<()> {
        let &CompressedUpload {
            target,
            level,
            size: [width, height, depth],
            internal,
            ..
        } = upload;
        let bytes = upload.expected as i32;
        unsafe {
            if is_layered(target) {
                let core = self.core.as_ref().ok_or(gl::INVALID_OPERATION)?;
                (core.compressed_sub_image_3d)(
                    target, level, x, y, z, width, height, depth, internal, bytes, pointer,
                );
            } else {
                gl::CompressedTexSubImage2D(
                    target, level, x, y, width, height, internal, bytes, pointer,
                );
            }
        }
        Ok(())
    }

    pub(super) fn define_compressed_image(&mut self, upload: &CompressedUpload) -> Result<Value> {
        let &CompressedUpload {
            id,
            target,
            level,
            size,
            internal,
            ..
        } = upload;
        upload
            .format
            .image_dimensions(size[0] as u32, size[1] as u32, level as u32)?;
        let pointer = self.compressed_pointer(upload)?;
        let image = Image::new(internal, size);
        // Charge against uncompressed residency, not just tiny transport
        // blocks: a provider may decompress before storing the texture.
        let storage = image.texels() * 4;
        let reservation = self.prepare_texture_storage(id, vec![((target, level), storage)])?;
        self.native_compressed_definition(upload, pointer)?;
        self.driver_result()?;
        self.commit_texture_storage(reservation)?;
        self.define_image(id, (target, level), image, (internal, gl::UNSIGNED_BYTE))?;
        self.driver_reply()
    }

    fn native_compressed_definition(
        &self,
        upload: &CompressedUpload,
        pointer: *const c_void,
    ) -> Result<()> {
        let &CompressedUpload {
            target,
            level,
            size: [width, height, depth],
            internal,
            ..
        } = upload;
        let bytes = upload.expected as i32;
        unsafe {
            if is_layered(target) {
                let core = self.core.as_ref().ok_or(gl::INVALID_OPERATION)?;
                (core.compressed_image_3d)(
                    target, level, internal, width, height, depth, 0, bytes, pointer,
                );
            } else {
                gl::CompressedTexImage2D(target, level, internal, width, height, 0, bytes, pointer);
            }
        }
        Ok(())
    }

    fn compressed_pointer(&self, upload: &CompressedUpload) -> Result<*const c_void> {
        let (c, expected) = (upload.command, upload.expected);
        if c.op.ends_with("FromBuffer") {
            let size = c.n(upload.size_index)?;
            if size < 0 || size as usize != expected {
                return Err(gl::INVALID_VALUE);
            }
            let offset_index = upload.size_index + 1;
            self.unpack_pointer(
                c,
                upload.bytes,
                true,
                offset_index,
                expected,
                gl::UNSIGNED_BYTE,
            )
        } else {
            let bytes = upload.bytes.ok_or(gl::INVALID_VALUE)?;
            if bytes.len() != expected {
                return Err(gl::INVALID_VALUE);
            }
            Ok(bytes.as_ptr().cast())
        }
    }
}

/// Width and height at `index`, within what the level can hold.
fn compressed_extent(c: &Command, level: i32, index: usize) -> Result<[i32; 2]> {
    if !(0..=12).contains(&level) {
        return Err(gl::INVALID_VALUE);
    }
    let size = c.signed(index)?;
    if size
        .iter()
        .any(|side| !(0..=(4096 >> level)).contains(side))
    {
        return Err(gl::INVALID_VALUE);
    }
    Ok(size)
}
