//! GLES3 layered attachments and the depth/stencil alias retain exact image identity.
use super::framebuffer_attachments::{Attachment, DEPTH_STENCIL_ATTACHMENT};
use super::texture_targets::{ARRAY, VOLUME};
use super::{ApiVersion, Command, Kind, Result, WebGl, gl};

impl WebGl {
    pub(super) fn core_detach_resource(&mut self, id: u32, kind: Kind) -> Result<()> {
        if id == 0 {
            return Ok(());
        }
        for (target, framebuffer) in [
            (super::framebuffer_guard::DRAW, self.framebuffer),
            (super::framebuffer_guard::READ, self.read_framebuffer),
        ] {
            if framebuffer == 0 {
                continue;
            }
            let removed: Vec<_> = self
                .objects
                .get(framebuffer, Kind::Framebuffer)?
                .framebuffer_attachments
                .iter()
                .filter_map(|(&point, entry)| {
                    (entry.id == id && entry.kind == kind).then_some(point)
                })
                .collect();
            for &point in &removed {
                self.core_apply_attachment(target, point, None)?;
            }
            self.driver_result()?;
            for point in removed {
                self.objects
                    .get_mut(framebuffer, Kind::Framebuffer)?
                    .framebuffer_attachments
                    .remove(&point);
                self.objects.release(id);
            }
        }
        Ok(())
    }
    pub(super) fn core_attach_framebuffer(&mut self, c: &Command) -> Result<()> {
        if self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_OPERATION);
        }
        let target = c.u(0)?;
        let framebuffer = self.core_framebuffer_id(target)?;
        if framebuffer == 0 {
            return Err(gl::INVALID_OPERATION);
        }
        let point = c.u(1)?;
        self.require_core_attachment_point(point, c.op == "framebufferTextureLayer")?;
        let attachment = match c.op.as_str() {
            "framebufferTextureLayer" => self.layer_attachment(c)?,
            "framebufferTexture2D" => self.texture_attachment(c)?,
            _ => self.renderbuffer_attachment(c)?,
        };
        self.replace_core_attachment((target, framebuffer), point, attachment)
    }

    fn require_core_attachment_point(&self, point: u32, layered: bool) -> Result<()> {
        if layered
            && (gl::COLOR_ATTACHMENT0..=gl::COLOR_ATTACHMENT0 + 31).contains(&point)
            && !self.color_attachment_allowed(point)
        {
            // GLES3's layered attachment command distinguishes a recognized
            // but unavailable color slot. Texture2D/Renderbuffer instead use
            // INVALID_ENUM for points outside MAX_COLOR_ATTACHMENTS.
            // Khronos ES3 reference pages: glFramebufferTexture2D/Layer.
            return Err(gl::INVALID_OPERATION);
        }
        self.require_attachment_point(point)
    }

    /// GLES3.0 §4.4.2: null texture detachment ignores level, face and
    /// layer, including negative or otherwise impossible image indices.
    fn layer_attachment(&self, c: &Command) -> Result<Option<Attachment>> {
        let id = c.u(2)?;
        if id == 0 {
            return Ok(None);
        }
        let level = attachment_level(c, 3)?;
        let layer = c.n(4)?;
        if layer < 0 {
            return Err(gl::INVALID_VALUE);
        }
        let target = self.objects.get(id, Kind::Texture)?.buffer_target;
        let layers = match target {
            ARRAY => 256,
            VOLUME => 4096,
            _ => return Err(gl::INVALID_OPERATION),
        };
        if layer >= layers {
            return Err(gl::INVALID_VALUE);
        }
        self.attachment(id, Kind::Texture, (target, level, Some(layer)))
    }

    fn texture_attachment(&self, c: &Command) -> Result<Option<Attachment>> {
        let id = c.u(3)?;
        if id == 0 {
            // The target argument is still required, but any value will do.
            return c.u(2).map(|_| None);
        }
        let level = attachment_level(c, 4)?;
        let target = c.u(2)?;
        super::texture_targets::image_slot(target)?;
        self.attachment(id, Kind::Texture, (target, level, None))
    }

    fn renderbuffer_attachment(&self, c: &Command) -> Result<Option<Attachment>> {
        let id = c.u(3)?;
        let target = c.u(2)?;
        if target != gl::RENDERBUFFER {
            return Err(gl::INVALID_ENUM);
        }
        self.attachment(id, Kind::Renderbuffer, (target, 0, None))
    }

    /// Set one logical point, or restore the previous images if the driver refuses.
    fn replace_core_attachment(
        &mut self,
        (target, framebuffer): (u32, u32),
        point: u32,
        attachment: Option<Attachment>,
    ) -> Result<()> {
        let points: &[u32] = if point == DEPTH_STENCIL_ATTACHMENT {
            &[gl::DEPTH_ATTACHMENT, gl::STENCIL_ATTACHMENT]
        } else {
            &[point]
        };
        let previous = self
            .objects
            .get(framebuffer, Kind::Framebuffer)?
            .framebuffer_attachments
            .clone();
        for &point in points {
            self.core_apply_attachment(target, point, attachment)?;
        }
        if let Err(error) = self.driver_result() {
            for &point in points {
                self.core_apply_attachment(target, point, previous.get(&point).copied())?;
            }
            self.driver_result()?;
            return Err(error);
        }
        for &point in points {
            self.record_core_attachment(framebuffer, point, attachment)?;
            if let Some(old) = previous.get(&point) {
                self.objects.release(old.id);
            }
        }
        Ok(())
    }

    fn record_core_attachment(
        &mut self,
        framebuffer: u32,
        point: u32,
        attachment: Option<Attachment>,
    ) -> Result<()> {
        if let Some(attachment) = attachment {
            self.objects.retain(attachment.id, attachment.kind)?;
        }
        let entries = &mut self
            .objects
            .get_mut(framebuffer, Kind::Framebuffer)?
            .framebuffer_attachments;
        if let Some(attachment) = attachment {
            entries.insert(point, attachment);
        } else {
            entries.remove(&point);
        }
        Ok(())
    }

    pub(super) fn core_apply_attachment(
        &self,
        target: u32,
        point: u32,
        entry: Option<Attachment>,
    ) -> Result<()> {
        // WebGL2 inherits GLES3.0 attachment semantics. Our GLES3.1 provider
        // additionally rejects immutable levels outside allocated storage;
        // GLES3.0 permits the attachment and makes the framebuffer incomplete.
        // Keep the exact browser image identity, but detach this nonexistent
        // native image so the stricter provider cannot retain an old image.
        let entry = if let Some(entry) = entry {
            if entry.kind == Kind::Texture {
                let object = self.objects.get(entry.id, Kind::Texture)?;
                if object.immutable_levels != 0 && entry.level as u32 >= object.immutable_levels {
                    None
                } else {
                    Some(entry)
                }
            } else {
                Some(entry)
            }
        } else {
            None
        };
        unsafe {
            match entry {
                Some(entry) if entry.kind == Kind::Texture && entry.layer.is_some() => {
                    (self
                        .core
                        .as_ref()
                        .ok_or(gl::INVALID_OPERATION)?
                        .framebuffer_layer)(
                        target,
                        point,
                        entry.native,
                        entry.level,
                        entry.layer.unwrap(),
                    );
                }
                Some(entry) if entry.kind == Kind::Texture => {
                    gl::FramebufferTexture2D(target, point, entry.target, entry.native, entry.level)
                }
                _ => gl::FramebufferRenderbuffer(
                    target,
                    point,
                    gl::RENDERBUFFER,
                    entry.map_or(0, |entry| entry.native),
                ),
            }
        }
        Ok(())
    }
}

fn attachment_level(c: &Command, index: usize) -> Result<i32> {
    let level = c.n(index)?;
    if !(0..=12).contains(&level) {
        return Err(gl::INVALID_VALUE);
    }
    Ok(level)
}
