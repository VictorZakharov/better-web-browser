//! Copy paths have the same dimension/resource bounds as explicit texture uploads.
use super::core_textures::Image;
use super::texture_capabilities::TextureCapability;
use super::texture_images::{ImageKey, check_image_extent};
use super::{Command, Kind, Result, WebGl, gl};
use serde_json::Value;

/// The destination of a WebGL1 framebuffer copy.
struct Destination {
    id: u32,
    key: ImageKey,
    width: i32,
    height: i32,
}

impl WebGl {
    pub(super) fn copy_texture(&mut self, c: &Command) -> Result<Value> {
        if self.options.api == super::ApiVersion::Two {
            return self.copy_core_texture(c);
        }
        let target = c.u(0)?;
        let slot = super::texture_targets::image_slot(target)?;
        let id = self.textures[self.texture_unit][slot];
        self.objects.get(id, Kind::Texture)?;
        let level = c.n(1)?;
        let sub = c.op == "copyTexSubImage2D";
        if sub {
            self.check_copied_image(id, (target, level))?;
        }
        self.validate_framebuffer()?;
        let [width, height] = c.signed(if sub { 6 } else { 5 })?;
        check_image_extent(level, width, height)?;
        let destination = Destination {
            id,
            key: (target, level),
            width,
            height,
        };
        if sub {
            self.copy_into_image(c, &destination)
        } else {
            self.copy_new_image(c, &destination)
        }
    }

    /// Depth images cannot be updated from a framebuffer.
    fn check_copied_image(&self, id: u32, key: ImageKey) -> Result<()> {
        let images = &self.objects.get(id, Kind::Texture)?.texture_images;
        if images
            .get(&key)
            .is_some_and(|(format, _)| super::depth_textures::is_depth(*format))
        {
            return Err(gl::INVALID_OPERATION);
        }
        Ok(())
    }

    fn copy_new_image(&mut self, c: &Command, destination: &Destination) -> Result<Value> {
        let &Destination {
            id,
            key: (target, level),
            width,
            height,
        } = destination;
        let format = c.u(2)?;
        self.check_copy_format(format)?;
        if c.n(7)? != 0 || (target != gl::TEXTURE_2D && width != height) {
            return Err(gl::INVALID_VALUE);
        }
        let storage = width as usize * height as usize * 4;
        let reservation = self.prepare_texture_storage(id, vec![((target, level), storage)])?;
        let floating = self.color_read_type()? == gl::FLOAT;
        let [x, y] = c.signed(3)?;
        if floating {
            let source = [x, y, width, height];
            self.copy_float_to_normalized(target, level, format, source, None)?;
        } else {
            unsafe {
                gl::CopyTexImage2D(target, level, format, x, y, width, height, 0);
            }
        }
        self.driver_result()?;
        self.commit_texture_storage(reservation)?;
        let image = Image::new(format, [width, height, 1]);
        self.define_image(id, (target, level), image, (format, gl::UNSIGNED_BYTE))?;
        Ok(Value::Null)
    }

    fn check_copy_format(&self, format: u32) -> Result<()> {
        if super::depth_textures::is_depth(format)
            && self.extensions.textures.enabled(TextureCapability::Depth)
        {
            return Err(gl::INVALID_OPERATION);
        }
        if ![
            gl::ALPHA,
            gl::RGB,
            gl::RGBA,
            gl::LUMINANCE,
            gl::LUMINANCE_ALPHA,
        ]
        .contains(&format)
        {
            return Err(gl::INVALID_ENUM);
        }
        Ok(())
    }

    fn copy_into_image(&mut self, c: &Command, destination: &Destination) -> Result<Value> {
        let &Destination {
            id,
            key: (target, level),
            width,
            height,
        } = destination;
        let (format, kind) = *self
            .objects
            .get(id, Kind::Texture)?
            .texture_images
            .get(&(target, level))
            .ok_or(gl::INVALID_OPERATION)?;
        let [xoffset, yoffset] = c.signed(2)?;
        if xoffset < 0 || yoffset < 0 {
            return Err(gl::INVALID_VALUE);
        }
        let floating = kind == gl::UNSIGNED_BYTE && self.color_read_type()? == gl::FLOAT;
        let [x, y] = c.signed(4)?;
        if floating {
            // EXT_color_buffer_half_float issue 9 retains the GLES2
            // float-to-normalized CopyTex(Sub)Image conversion contract.
            let (source, offsets) = ([x, y, width, height], [xoffset, yoffset]);
            self.copy_float_to_normalized(target, level, format, source, Some(offsets))?;
        } else {
            unsafe {
                gl::CopyTexSubImage2D(target, level, xoffset, yoffset, x, y, width, height);
            }
        }
        self.driver_result()?;
        Ok(Value::Null)
    }
}
