//! Browser-owned image definitions: extents, mip chains and their metadata.
use super::core_textures::Image;
use super::texture_targets::VOLUME;
use super::{Kind, Result, WebGl, gl};

/// The target and level that name one image of a texture.
pub(super) type ImageKey = (u32, i32);

const CUBE_FACES: [u32; 6] = [0x8515, 0x8516, 0x8517, 0x8518, 0x8519, 0x851a];

/// The image targets of a texture bound to `slot`.
pub(super) fn faces(slot: usize, target: &u32) -> &[u32] {
    if slot == 1 {
        &CUBE_FACES
    } else {
        std::slice::from_ref(target)
    }
}

/// Level and extent bounds of a two-dimensional image or cube face.
pub(super) fn check_image_extent(level: i32, width: i32, height: i32) -> Result<()> {
    if !(0..=12).contains(&level) || !(0..=4096).contains(&width) || !(0..=4096).contains(&height) {
        return Err(gl::INVALID_VALUE);
    }
    Ok(())
}

/// Immutable storage has at least one level, and none below 1x1.
pub(super) fn check_level_count(levels: i32, largest: i32) -> Result<()> {
    if levels < 1 {
        return Err(gl::INVALID_VALUE);
    }
    if levels as u32 > 32 - (largest as u32).leading_zeros() {
        return Err(gl::INVALID_OPERATION);
    }
    Ok(())
}

impl Image {
    pub(super) fn new(internal: u32, [width, height, depth]: [i32; 3]) -> Self {
        Self {
            internal,
            width: width as u32,
            height: height as u32,
            depth: depth as u32,
        }
    }

    /// Whether the box lies in the image; negative offsets and sizes never do.
    pub(super) fn contains(&self, offset: [i32; 3], size: [i32; 3]) -> bool {
        let extent = [self.width, self.height, self.depth];
        offset
            .into_iter()
            .zip(size)
            .zip(extent)
            .all(|((offset, size), extent)| {
                offset >= 0 && size >= 0 && offset as u64 + size as u64 <= u64::from(extent)
            })
    }

    /// The image `shift` levels below this one. Array layers never shrink.
    pub(super) fn smaller(self, shift: i32, target: u32) -> Self {
        Self {
            internal: self.internal,
            width: (self.width >> shift).max(1),
            height: (self.height >> shift).max(1),
            depth: if target == VOLUME {
                (self.depth >> shift).max(1)
            } else {
                self.depth
            },
        }
    }

    pub(super) fn texels(&self) -> usize {
        self.width as usize * self.height as usize * self.depth as usize
    }
}

impl WebGl {
    pub(super) fn defined_image(&self, id: u32, key: ImageKey) -> Result<Image> {
        self.objects
            .get(id, Kind::Texture)?
            .core_images
            .get(&key)
            .copied()
            .ok_or(gl::INVALID_OPERATION)
    }

    /// Immutable storage cannot be defined again, only updated.
    pub(super) fn require_mutable_texture(&self, id: u32) -> Result<()> {
        if self.objects.get(id, Kind::Texture)?.immutable_levels != 0 {
            return Err(gl::INVALID_OPERATION);
        }
        Ok(())
    }

    /// Commands with CPU bytes are not the unpack-buffer overloads: their owned
    /// pointer must never be read as an offset into an author's buffer.
    pub(super) fn require_no_unpack_buffer(&self) -> Result<()> {
        self.require_no_pixel_buffer(super::core_buffers::PIXEL_UNPACK)
    }

    pub(super) fn require_no_pixel_buffer(&self, target: u32) -> Result<()> {
        if self
            .core_buffer_bindings
            .get(&target)
            .is_some_and(|id| *id != 0)
        {
            return Err(gl::INVALID_OPERATION);
        }
        Ok(())
    }

    /// Record a new image with the format and type that later updates must match.
    pub(super) fn define_image(
        &mut self,
        id: u32,
        key: ImageKey,
        image: Image,
        pixels: (u32, u32),
    ) -> Result<()> {
        let object = self.objects.get_mut(id, Kind::Texture)?;
        object.core_images.insert(key, image);
        object.texture_images.insert(key, pixels);
        Ok(())
    }

    /// Allocate every level of `base` at once. The caller initializes the images
    /// where the driver does not, and then records them.
    pub(super) fn allocate_immutable(
        &mut self,
        id: u32,
        target: u32,
        levels: i32,
        base: Image,
        texel_bytes: usize,
    ) -> Result<Vec<(ImageKey, Image)>> {
        let slot = self.texture_slot(target)?;
        let mut images = Vec::new();
        for level in 0..levels {
            let image = base.smaller(level, target);
            for &face in faces(slot, &target) {
                images.push(((face, level), image));
            }
        }
        let allocations = images
            .iter()
            .map(|(key, image)| (*key, image.texels() * texel_bytes))
            .collect();
        let reservation = self.prepare_texture_storage(id, allocations)?;
        let core = self.core.as_ref().ok_or(gl::INVALID_OPERATION)?;
        let (width, height) = (base.width as i32, base.height as i32);
        // No pointer input. The native WebGL-compatible provider initializes all
        // levels of two-dimensional storage.
        unsafe {
            if slot >= 2 {
                let depth = base.depth as i32;
                (core.texture_storage_3d)(target, levels, base.internal, width, height, depth);
            } else {
                (core.texture_storage_2d)(target, levels, base.internal, width, height);
            }
        }
        self.driver_result()?;
        self.commit_texture_storage(reservation)?;
        Ok(images)
    }

    pub(super) fn define_immutable(
        &mut self,
        id: u32,
        levels: i32,
        images: Vec<(ImageKey, Image)>,
        pixels: (u32, u32),
    ) -> Result<()> {
        let object = self.objects.get_mut(id, Kind::Texture)?;
        object.immutable_levels = levels as u32;
        object.core_images.clear();
        object.texture_images.clear();
        for (key, image) in images {
            object.core_images.insert(key, image);
            object.texture_images.insert(key, pixels);
        }
        Ok(())
    }
}
