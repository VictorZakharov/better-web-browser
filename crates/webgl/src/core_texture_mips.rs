//! Generated GLES3 mip definitions share the upload validation metadata.
use super::core_textures::Image;
use super::texture_images::{ImageKey, faces};
use super::texture_targets::VOLUME;
use super::{Command, Kind, Result, WebGl, gl};
use serde_json::Value;

/// The levels that a generation defines, with the format each keeps and its charge.
#[derive(Default)]
pub(super) struct MipChain {
    images: Vec<(ImageKey, Image, (u32, u32))>,
    allocations: Vec<(ImageKey, usize)>,
}

impl MipChain {
    /// Add the levels below `base`, down to `last`.
    pub(super) fn extend(
        &mut self,
        (face, base): ImageKey,
        last: i32,
        image: Image,
        pixels: (u32, u32),
        texel_bytes: usize,
    ) {
        for level in base + 1..=last {
            let image = image.smaller(level - base, face);
            self.allocations
                .push(((face, level), image.texels() * texel_bytes));
            self.images.push(((face, level), image, pixels));
        }
    }
}

impl WebGl {
    pub(super) fn core_generate_mipmap(&mut self, c: &Command) -> Result<Value> {
        let target = c.u(0)?;
        let slot = self.texture_slot(target)?;
        let id = self.textures[self.texture_unit][slot];
        self.objects.get(id, Kind::Texture)?;
        let mut base = 0;
        let mut maximum = 0;
        unsafe {
            gl::GetTexParameteriv(target, 0x813c, &mut base);
            gl::GetTexParameteriv(target, 0x813d, &mut maximum);
        }
        self.driver_result()?;
        let mut chain = MipChain::default();
        for &face in faces(slot, &target) {
            self.plan_core_mips(&mut chain, id, (face, base), maximum)?;
        }
        // GLES3, unlike WebGL1, permits non-power-of-two mip chains and core
        // sRGB formats. ANGLE checks renderability/filterability and cube completeness.
        self.generate_mips(target, id, chain)
    }

    fn plan_core_mips(
        &self,
        chain: &mut MipChain,
        id: u32,
        key: ImageKey,
        maximum: i32,
    ) -> Result<()> {
        let image = self.defined_image(id, key)?;
        if image.width == 0
            || image.height == 0
            || super::compressed_formats::format(image.internal).is_ok()
        {
            return Err(gl::INVALID_OPERATION);
        }
        let object = self.objects.get(id, Kind::Texture)?;
        let (face, base) = key;
        let depth = if face == VOLUME { image.depth } else { 1 };
        let largest = image.width.max(image.height).max(depth);
        let mut last = (base + largest.ilog2() as i32).min(maximum);
        if object.immutable_levels != 0 {
            last = last.min(object.immutable_levels as i32 - 1);
        }
        let pixels = object.texture_images[&key];
        let (_, storage) = super::core_texture_formats::upload(image.internal, pixels.0, pixels.1)?;
        chain.extend(key, last, image, pixels, storage);
        Ok(())
    }

    /// Failed generation never commits budget or image metadata.
    pub(super) fn generate_mips(&mut self, target: u32, id: u32, chain: MipChain) -> Result<Value> {
        let reservation = self.prepare_texture_storage(id, chain.allocations)?;
        unsafe {
            gl::GenerateMipmap(target);
        }
        self.driver_result()?;
        self.commit_texture_storage(reservation)?;
        let object = self.objects.get_mut(id, Kind::Texture)?;
        for (key, image, pixels) in chain.images {
            object.core_images.insert(key, image);
            object.texture_images.insert(key, pixels);
        }
        Ok(Value::Null)
    }
}
