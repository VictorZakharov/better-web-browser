//! WebGL1 mip regeneration shares upload lifetime high-water accounting.
use super::core_texture_mips::MipChain;
use super::texture_images::{ImageKey, faces};
use super::{Kind, Result, WebGl, gl};
use serde_json::Value;

impl WebGl {
    pub(super) fn generate_legacy_mips(
        &mut self,
        target: u32,
        slot: usize,
        id: u32,
    ) -> Result<Value> {
        self.objects.get(id, Kind::Texture)?;
        let mut chain = MipChain::default();
        for &face in faces(slot, &target) {
            self.plan_legacy_mips(&mut chain, id, (face, 0))?;
        }
        // Native validation still decides cube completeness and filterability.
        self.generate_mips(target, id, chain)
    }

    fn plan_legacy_mips(&self, chain: &mut MipChain, id: u32, key: ImageKey) -> Result<()> {
        let base = self.defined_image(id, key)?;
        let pixels = self.objects.get(id, Kind::Texture)?.texture_images[&key];
        let format =
            super::texture_formats::texture_format(pixels.0, pixels.1, &self.extensions.textures)?;
        // Zero is no power of two either.
        if !base.width.is_power_of_two() || !base.height.is_power_of_two() {
            return Err(gl::INVALID_OPERATION);
        }
        let last = base.width.max(base.height).ilog2() as i32;
        let image = super::core_textures::Image {
            internal: pixels.0,
            ..base
        };
        chain.extend(key, last, image, pixels, format.storage_bytes);
        Ok(())
    }
}
