//! Immutable compressed storage shares owned mip/layer metadata with sized images.
use super::core_textures::Image;
use super::texture_images::check_level_count;
use super::texture_targets::{ARRAY, VOLUME};
use super::{ApiVersion, Command, Result, WebGl, gl};
use serde_json::Value;

impl WebGl {
    pub(super) fn compressed_texture_storage(&mut self, c: &Command) -> Result<Value> {
        if self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_OPERATION);
        }
        let target = c.u(0)?;
        let slot = self.texture_slot(target)?;
        let internal = c.u(2)?;
        self.admitted_compressed_format(internal)?;
        // BC families are 2D blocks: their GLES extensions allow array slices,
        // not volumetric TEXTURE_3D storage.
        if target == VOLUME {
            return Err(gl::INVALID_OPERATION);
        }
        let id = self.textures[self.texture_unit][slot];
        self.require_mutable_texture(id)?;
        self.allocate_compressed(c, id, target, internal)?;
        Ok(Value::Null)
    }

    fn allocate_compressed(
        &mut self,
        c: &Command,
        id: u32,
        target: u32,
        internal: u32,
    ) -> Result<()> {
        let array = target == ARRAY;
        let levels = c.n(1)?;
        let [width, height] = c.signed(3)?;
        let depth = if array { c.n(5)? } else { 1 };
        check_extent(target, [width, height, depth])?;
        check_level_count(levels, width.max(height))?;
        let base = Image::new(internal, [width, height, depth]);
        let images = self.allocate_immutable(id, target, levels, base, 4)?;
        for ((face, level), image) in &images {
            self.initialize_compressed_image(*face, *level, *image, array)?;
        }
        self.define_immutable(id, levels, images, (internal, gl::UNSIGNED_BYTE))
    }

    /// The block layout of `internal`, once its extension is enabled.
    pub(super) fn admitted_compressed_format(
        &self,
        internal: u32,
    ) -> Result<super::compressed_formats::Format> {
        let format = super::compressed_formats::format(internal)?;
        if !self.extensions.compressed.enabled(format.family) {
            return Err(gl::INVALID_ENUM);
        }
        Ok(format)
    }
}

fn check_extent(target: u32, [width, height, depth]: [i32; 3]) -> Result<()> {
    if !(1..=4096).contains(&width)
        || !(1..=4096).contains(&height)
        || !(1..=256).contains(&depth)
        || target == gl::TEXTURE_CUBE_MAP && width != height
    {
        return Err(gl::INVALID_VALUE);
    }
    Ok(())
}
