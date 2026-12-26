//! Native capability does not broaden WebGL1's color attachment format contract.
//! Legacy alpha/luminance images are sampleable but not color-renderable.
use super::framebuffer_attachments::Attachment;
use super::{Kind, Result, WebGl, gl};

impl WebGl {
    pub(super) fn framebuffer_status(&self) -> Result<u32> {
        if self.options.api == super::ApiVersion::Two {
            return self.core_framebuffer_status(super::framebuffer_guard::DRAW);
        }
        if self.framebuffer != 0 && self.depth_stencil_conflict()? {
            return Ok(gl::FRAMEBUFFER_UNSUPPORTED);
        }
        let status = unsafe { gl::CheckFramebufferStatus(gl::FRAMEBUFFER) };
        if self.framebuffer == 0 || status != gl::FRAMEBUFFER_COMPLETE {
            return Ok(status);
        }
        Ok(self.color_conflict()?.unwrap_or(status))
    }

    /// Whether the depth and stencil attachments break WebGL1's narrower contract.
    fn depth_stencil_conflict(&self) -> Result<bool> {
        let entries = &self
            .objects
            .get(self.framebuffer, Kind::Framebuffer)?
            .framebuffer_attachments;
        let points = [
            gl::DEPTH_ATTACHMENT,
            gl::STENCIL_ATTACHMENT,
            super::framebuffer_attachments::DEPTH_STENCIL_ATTACHMENT,
        ];
        let attached = points.iter().filter(|point| entries.contains_key(point));
        if attached.count() > 1 {
            return Ok(true);
        }
        for point in points {
            if let Some(entry) = entries.get(&point) {
                let format = self.attached_format(entry)?;
                // Native status handles undefined storage.
                if format != 0 && Some(format) != required_format(point, entry.kind) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// The format of an attached image, zero without storage.
    fn attached_format(&self, entry: &Attachment) -> Result<u32> {
        let object = self.objects.get(entry.id, entry.kind)?;
        Ok(if entry.kind == Kind::Texture {
            object
                .texture_images
                .get(&(entry.target, 0))
                .map_or(0, |image| image.0)
        } else {
            object.renderbuffer_format
        })
    }

    /// The status of color attachments that only WebGL refuses.
    fn color_conflict(&self) -> Result<Option<u32>> {
        let entries = &self
            .objects
            .get(self.framebuffer, Kind::Framebuffer)?
            .framebuffer_attachments;
        let mut images = std::collections::HashSet::new();
        for (&point, entry) in entries {
            if !self.color_attachment_allowed(point) {
                continue;
            }
            if !images.insert((entry.id, entry.target)) {
                // WebGL rejects aliasing one image through multiple color slots,
                // even if the GLES provider considers that physical FBO complete.
                return Ok(Some(gl::FRAMEBUFFER_UNSUPPORTED));
            }
            if entry.kind != Kind::Texture {
                continue;
            }
            let image = self
                .objects
                .get(entry.id, Kind::Texture)?
                .texture_images
                .get(&(entry.target, 0));
            if image.is_some_and(|(format, _)| {
                ![gl::RGBA, gl::RGB, super::texture_color_space::SRGB_ALPHA].contains(format)
            }) {
                return Ok(Some(gl::FRAMEBUFFER_INCOMPLETE_ATTACHMENT));
            }
        }
        Ok(None)
    }

    pub(super) fn validate_framebuffer(&self) -> Result<()> {
        // Only browser code can allocate/replace the private default surface;
        // successful allocation establishes its completeness until retirement.
        if self.framebuffer == 0 {
            return Ok(());
        }
        if self.framebuffer_status()? == gl::FRAMEBUFFER_COMPLETE {
            Ok(())
        } else {
            Err(gl::INVALID_FRAMEBUFFER_OPERATION)
        }
    }
}

/// The only format that WebGL1 allows at a depth or stencil point.
fn required_format(point: u32, kind: Kind) -> Option<u32> {
    match (point, kind) {
        (gl::DEPTH_ATTACHMENT, Kind::Texture) => Some(super::depth_textures::DEPTH_COMPONENT),
        (gl::DEPTH_ATTACHMENT, _) => Some(gl::DEPTH_COMPONENT16),
        (gl::STENCIL_ATTACHMENT, Kind::Texture) => None,
        (gl::STENCIL_ATTACHMENT, _) => Some(gl::STENCIL_INDEX8),
        _ => Some(super::depth_textures::DEPTH_STENCIL),
    }
}
