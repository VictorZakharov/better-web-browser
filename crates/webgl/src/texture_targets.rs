//! Versioned texture binding slots never confuse volume and cube targets.
use super::{ApiVersion, Result, WebGl, gl};
pub(super) const VOLUME: u32 = 0x806f;
pub(super) const ARRAY: u32 = 0x8c1a;
pub(super) fn target(slot: usize) -> u32 {
    [gl::TEXTURE_2D, gl::TEXTURE_CUBE_MAP, VOLUME, ARRAY][slot]
}
/// Volume and array textures take the three-dimensional entry points.
pub(super) fn is_layered(target: u32) -> bool {
    [VOLUME, ARRAY].contains(&target)
}
/// The binding slot of a two-dimensional image target: the texture or one cube face.
pub(super) fn image_slot(target: u32) -> Result<usize> {
    match target {
        gl::TEXTURE_2D => Ok(0),
        gl::TEXTURE_CUBE_MAP_POSITIVE_X..=gl::TEXTURE_CUBE_MAP_NEGATIVE_Z => Ok(1),
        _ => Err(gl::INVALID_ENUM),
    }
}
impl WebGl {
    pub(super) fn texture_slot(&self, target: u32) -> Result<usize> {
        match target {
            VOLUME if self.options.api == ApiVersion::Two => Ok(2),
            ARRAY if self.options.api == ApiVersion::Two => Ok(3),
            _ => super::textures::texture_slot(target),
        }
    }
}
