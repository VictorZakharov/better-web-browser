//! GLES3 copies use the selected read framebuffer and sized destination formats.
//! ANGLE validates source/destination component classes, MSAA and feedback;
//! the browser owns admission bounds, storage accounting and image metadata.
//! https://registry.khronos.org/OpenGL-Refpages/es3.0/html/glCopyTexImage2D.xhtml
use super::core_textures::Image;
use super::texture_images::{ImageKey, check_image_extent};
use super::volume_copy_conversion::Transfer;
use super::{Command, Kind, Result, WebGl, gl};
use serde_json::Value;

/// A checked destination, before the read framebuffer is considered.
struct CoreCopy {
    id: u32,
    key: ImageKey,
    width: i32,
    height: i32,
    internal: u32,
    place: Place,
}

enum Place {
    /// Update the existing image at this offset.
    Existing([i32; 2]),
    /// Define a new image with this storage, base format and type.
    New(super::texture_allocations::Reservation, (u32, u32)),
}

impl WebGl {
    pub(super) fn copy_core_texture(&mut self, command: &Command) -> Result<Value> {
        let copy = self.core_copy_request(command)?;
        // Copies read READ_FRAMEBUFFER, never the separately bound draw target.
        // Transparent default-buffer resolution is performed by dispatch first.
        self.validate_read_framebuffer()?;
        let source = copy.source(command)?;
        let conversion = Transfer::for_format(copy.internal).ok();
        if let Some(plan) = conversion {
            let retained = match &copy.place {
                Place::New(allocation, _) => allocation.counter(),
                Place::Existing(_) => self.resource_bytes,
            };
            self.validate_core_copy_workspace(plan, [copy.width, copy.height], retained)?;
        }
        copy.run(source);
        // Failed native copies must preserve the old image and budget charge.
        self.driver_result()?;
        self.finish_core_copy(copy, source, conversion)
    }

    fn core_copy_request(&self, command: &Command) -> Result<CoreCopy> {
        let target = command.u(0)?;
        let slot = super::texture_targets::image_slot(target)?;
        let id = self.textures[self.texture_unit][slot];
        self.objects.get(id, Kind::Texture)?;
        let sub = command.op == "copyTexSubImage2D";
        let level = command.n(1)?;
        let [width, height] = command.signed(if sub { 6 } else { 5 })?;
        check_image_extent(level, width, height)?;
        let key = (target, level);
        let size = [width, height, 1];
        let (internal, place) = if sub {
            self.existing_copy_target(command, id, key, size)?
        } else {
            self.new_copy_target(command, id, key, size)?
        };
        Ok(CoreCopy {
            id,
            key,
            width,
            height,
            internal,
            place,
        })
    }

    fn existing_copy_target(
        &self,
        command: &Command,
        id: u32,
        key: ImageKey,
        size: [i32; 3],
    ) -> Result<(u32, Place)> {
        let image = self.defined_image(id, key)?;
        let [x, y] = command.signed(2)?;
        if !image.contains([x, y, 0], size) {
            return Err(gl::INVALID_VALUE);
        }
        Ok((image.internal, Place::Existing([x, y])))
    }

    fn new_copy_target(
        &self,
        command: &Command,
        id: u32,
        key: ImageKey,
        size: [i32; 3],
    ) -> Result<(u32, Place)> {
        self.require_mutable_texture(id)?;
        let internal = command.u(2)?;
        self.validate_normalized_texture(internal, gl::INVALID_ENUM)?;
        let (base, kind, bytes) = copy_format(internal)?;
        let square = key.0 == gl::TEXTURE_2D || size[0] == size[1];
        if command.n(7)? != 0 || !square {
            return Err(gl::INVALID_VALUE);
        }
        let storage = Image::new(internal, size).texels() * bytes;
        let allocation = self.prepare_texture_storage(id, vec![(key, storage)])?;
        Ok((internal, Place::New(allocation, (base, kind))))
    }

    /// Charge and record a new image, then repair what the driver's copy got wrong.
    fn finish_core_copy(
        &mut self,
        copy: CoreCopy,
        source: [i32; 4],
        conversion: Option<Transfer>,
    ) -> Result<Value> {
        let (target, level) = copy.key;
        let (offsets, sub) = match copy.place {
            Place::Existing(offsets) => (offsets, true),
            Place::New(allocation, pixels) => {
                self.commit_texture_storage(allocation)?;
                let image = Image::new(copy.internal, [copy.width, copy.height, 1]);
                self.define_image(copy.id, copy.key, image, pixels)?;
                ([0, 0], false)
            }
        };
        if let Some(plan) = conversion {
            self.correct_rgb_copy_alpha(target, level, plan, source, offsets, sub)?;
        }
        Ok(Value::Null)
    }
}

impl CoreCopy {
    fn source(&self, command: &Command) -> Result<[i32; 4]> {
        let first = match self.place {
            Place::Existing(_) => 4,
            Place::New(..) => 3,
        };
        let [x, y] = command.signed(first)?;
        x.checked_add(self.width).ok_or(gl::INVALID_VALUE)?;
        y.checked_add(self.height).ok_or(gl::INVALID_VALUE)?;
        Ok([x, y, self.width, self.height])
    }

    fn run(&self, [x, y, width, height]: [i32; 4]) {
        let (target, level) = self.key;
        // SAFETY: browser-owned current bindings; bounded nonnegative extents;
        // no client pointers or author PBO state are consumed by GPU copies.
        unsafe {
            match self.place {
                Place::Existing([dx, dy]) => {
                    gl::CopyTexSubImage2D(target, level, dx, dy, x, y, width, height);
                }
                Place::New(..) => {
                    gl::CopyTexImage2D(target, level, self.internal, x, y, width, height, 0);
                }
            }
        }
    }
}

fn copy_format(internal: u32) -> Result<(u32, u32, usize)> {
    if [
        gl::ALPHA,
        gl::LUMINANCE,
        gl::LUMINANCE_ALPHA,
        gl::RGB,
        gl::RGBA,
    ]
    .contains(&internal)
    {
        return Ok((internal, gl::UNSIGNED_BYTE, 4));
    }
    let format = super::core_texture_formats::storage(internal)?;
    // Depth/stencil and other incompatible classes remain native GL errors,
    // not a browser substitution into a normalized RGBA destination.
    Ok((format.base, format.types[0], format.bytes))
}
