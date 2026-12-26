//! Float readback extends the byte transport without exposing driver pointers.
//! Format/type admission follows EXT_color_buffer_half_float's WebGL table.
use super::framebuffer_attachments::Attachment;
use super::readback_cache::Region;
use super::{ApiVersion, Command, Kind, MAX_UPLOAD_BYTES, Result, WebGl, gl};

/// A checked read into client memory.
struct Read {
    region: Region,
    format: u32,
    kind: u32,
    layout: super::pixel_layout::Layout,
    /// The source is the default framebuffer, whose hidden alpha may need repair.
    default_source: bool,
}

impl Read {
    fn is_rgba8(&self) -> bool {
        self.format == gl::RGBA && self.kind == gl::UNSIGNED_BYTE
    }
}

impl WebGl {
    pub(super) fn color_read_type(&mut self) -> Result<u32> {
        if self.options.api == ApiVersion::Two {
            self.validate_read_framebuffer()?;
            return Ok(gl::UNSIGNED_BYTE);
        }
        self.validate_framebuffer()?;
        if self.framebuffer == 0 || !self.extensions.textures.color_float() {
            return Ok(gl::UNSIGNED_BYTE);
        }
        let color = self
            .objects
            .get(self.framebuffer, Kind::Framebuffer)?
            .framebuffer_attachments
            .get(&gl::COLOR_ATTACHMENT0);
        Ok(match color {
            Some(entry) if self.is_float_attachment(entry)? => gl::FLOAT,
            _ => gl::UNSIGNED_BYTE,
        })
    }

    pub(super) fn is_float_attachment(&self, entry: &Attachment) -> Result<bool> {
        let object = self.objects.get(entry.id, entry.kind)?;
        Ok(if entry.kind == Kind::Texture {
            object
                .texture_images
                .get(&(entry.target, 0))
                .is_some_and(|(_, kind)| {
                    [gl::FLOAT, super::texture_formats::HALF_FLOAT].contains(kind)
                })
        } else {
            [
                super::texture_formats::RGBA32F,
                super::texture_formats::RGBA16F,
                super::texture_formats::RGB16F,
            ]
            .contains(&object.renderbuffer_format)
        })
    }

    pub(super) fn read_pixels(&mut self, c: &Command, input: Option<&[u8]>) -> Result<Vec<u8>> {
        self.read_pixels_data(c, input.map(std::borrow::Cow::Borrowed))
    }

    pub(super) fn read_pixels_data(
        &mut self,
        c: &Command,
        input: Option<std::borrow::Cow<'_, [u8]>>,
    ) -> Result<Vec<u8>> {
        let _default_read = self.resolved_default_read()?;
        let read = self.read_request(c)?;
        let size = read.layout.size;
        if input.as_ref().is_some_and(|data| data.len() < size) {
            return Err(gl::INVALID_OPERATION);
        }
        let reusable = self.read_is_reusable(&read);
        if reusable && let Some(bytes) = self.readback_cache.read(read.region) {
            return Ok(bytes);
        }
        let mut bytes = destination(input, size);
        let Region {
            x,
            y,
            width,
            height,
        } = read.region;
        let pointer = bytes.as_mut_ptr().cast();
        unsafe {
            gl::ReadPixels(x, y, width, height, read.format, read.kind, pointer);
        }
        self.driver_result()?;
        if read.default_source && !self.options.alpha && read.is_rgba8() {
            self.make_opaque(&read, &mut bytes);
        }
        if reusable {
            self.resource_bytes += self.readback_cache.record(
                read.region,
                &bytes,
                self.resource_limit.saturating_sub(self.resource_bytes),
            );
        }
        Ok(bytes)
    }

    fn read_request(&mut self, c: &Command) -> Result<Read> {
        // A client-memory read and a pixel-pack-buffer offset are distinct overloads.
        self.require_no_pixel_buffer(super::core_buffers::PIXEL_PACK)?;
        let [width, height] = c.signed(2)?;
        if width < 0 || height < 0 {
            return Err(gl::INVALID_VALUE);
        }
        let [format, kind] = c.unsigned(4)?;
        let core = self.options.api == ApiVersion::Two;
        let pixel_bytes = if core {
            self.core_read_pair(format, kind)?
        } else {
            self.legacy_read_pair(format, kind)?
        };
        let layout = super::pixel_layout::Store::native(
            self.options.api,
            super::pixel_layout::Direction::Pack,
        )?
        .layout(width as usize, height as usize, 1, pixel_bytes, false)?;
        if layout.size > MAX_UPLOAD_BYTES {
            return Err(gl::OUT_OF_MEMORY);
        }
        if (c.u(6)? as usize) < layout.size {
            return Err(gl::INVALID_OPERATION);
        }
        let [x, y] = c.signed(0)?;
        let source = if core {
            self.read_framebuffer
        } else {
            self.framebuffer
        };
        Ok(Read {
            region: Region {
                x,
                y,
                width,
                height,
            },
            format,
            kind,
            layout,
            default_source: source == 0,
        })
    }

    /// WebGL1 reads RGBA only, as floats exactly when the source holds floats.
    fn legacy_read_pair(&mut self, format: u32, kind: u32) -> Result<usize> {
        let float = kind == gl::FLOAT;
        if format != gl::RGBA
            || ![gl::UNSIGNED_BYTE, gl::FLOAT].contains(&kind)
            || float && !self.extensions.textures.color_float()
        {
            return Err(gl::INVALID_OPERATION);
        }
        if float != (self.color_read_type()? == gl::FLOAT) {
            return Err(gl::INVALID_OPERATION);
        }
        Ok(if float { 16 } else { 4 })
    }

    /// A successful, tight, in-bounds RGBA8 read has no caller-owned
    /// padding to preserve. Reuse its owned native pixels while the default
    /// buffer is unchanged; arbitrary FBOs and pack routes remain native.
    fn read_is_reusable(&self, read: &Read) -> bool {
        let tight =
            read.layout.start == 0 && read.layout.row_stride == read.region.width as usize * 4;
        read.default_source
            && self.default_read_buffer != gl::NONE
            && read.is_rgba8()
            && tight
            && self.surface_contains(read.region)
    }

    fn surface_contains(&self, region: Region) -> bool {
        region.x >= 0
            && region.y >= 0
            && i64::from(region.x) + i64::from(region.width) <= i64::from(self.surface.width)
            && i64::from(region.y) + i64::from(region.height) <= i64::from(self.surface.height)
    }

    /// A surface without alpha reads as opaque; pixels outside it stay untouched.
    fn make_opaque(&self, read: &Read, bytes: &mut [u8]) {
        let Region {
            x,
            y,
            width,
            height,
        } = read.region;
        for row in 0..height as usize {
            for column in 0..width as usize {
                let sx = i64::from(x) + column as i64;
                let sy = i64::from(y) + row as i64;
                if sx >= 0
                    && sy >= 0
                    && sx < i64::from(self.surface.width)
                    && sy < i64::from(self.surface.height)
                {
                    bytes[read.layout.start + row * read.layout.row_stride + column * 4 + 3] = 255;
                }
            }
        }
    }
}

/// Preserve destination padding and out-of-bounds pixels, just like the
/// byte path. The native driver receives only our bounded owned storage.
fn destination(input: Option<std::borrow::Cow<'_, [u8]>>, size: usize) -> Vec<u8> {
    let Some(data) = input else {
        return vec![0u8; size];
    };
    let mut data = data.into_owned();
    data.truncate(size);
    // Exact-sized V8 copies move unchanged. Do not return excess
    // retained capacity or bytes beyond the admitted layout.
    if data.capacity() == size {
        data
    } else {
        data.into_boxed_slice().into_vec()
    }
}

#[cfg(test)]
mod owned_tests;
