//! WebGL1 has three distinct logical depth/stencil attachment points, unlike
//! GLES3's alias for a combined attachment. Retain each logical assignment so
//! invalid combinations are observable and detachment can recover correctly.
use super::{Command, Kind, Result, WebGl, gl};
use std::collections::HashMap;

pub(super) const DEPTH_STENCIL_ATTACHMENT: u32 = 0x821a;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Attachment {
    pub id: u32,
    pub native: u32,
    pub kind: Kind,
    pub target: u32,
    pub level: i32,
    pub layer: Option<i32>,
}

/// Depth, stencil and their combination, which exist beside the color points.
pub(super) fn is_depth_stencil_point(point: u32) -> bool {
    [
        gl::DEPTH_ATTACHMENT,
        gl::STENCIL_ATTACHMENT,
        DEPTH_STENCIL_ATTACHMENT,
    ]
    .contains(&point)
}

impl WebGl {
    pub(super) fn require_attachment_point(&self, point: u32) -> Result<()> {
        if self.color_attachment_allowed(point) || is_depth_stencil_point(point) {
            Ok(())
        } else {
            Err(gl::INVALID_ENUM)
        }
    }

    pub(super) fn attach_framebuffer(&mut self, c: &Command) -> Result<()> {
        super::framebuffers::require_target(c, gl::FRAMEBUFFER)?;
        if self.framebuffer == 0 {
            return Err(gl::INVALID_OPERATION);
        }
        let point = c.u(1)?;
        self.require_attachment_point(point)?;
        let (kind, target) = legacy_attachment_source(c)?;
        let attachment = self.attachment(c.u(3)?, kind, (target, 0, None))?;
        self.replace_attachment(point, attachment)
    }

    /// The live object `id` as an attachment; zero detaches.
    pub(super) fn attachment(
        &self,
        id: u32,
        kind: Kind,
        (target, level, layer): (u32, i32, Option<i32>),
    ) -> Result<Option<Attachment>> {
        if id == 0 {
            return Ok(None);
        }
        let object = self.objects.get(id, kind)?;
        if object.pending_delete {
            return Err(gl::INVALID_OPERATION);
        }
        Ok(Some(Attachment {
            id,
            native: object.native,
            kind,
            target,
            level,
            layer,
        }))
    }

    /// Set one point of the bound framebuffer, or keep all of them if the driver refuses.
    fn replace_attachment(&mut self, point: u32, attachment: Option<Attachment>) -> Result<()> {
        let previous = self
            .objects
            .get(self.framebuffer, Kind::Framebuffer)?
            .framebuffer_attachments
            .clone();
        let mut updated = previous.clone();
        if let Some(attachment) = attachment {
            updated.insert(point, attachment);
        } else {
            updated.remove(&point);
        }
        apply(&updated, self.extensions.max_color_attachments);
        if let Err(error) = self.driver_result() {
            apply(&previous, self.extensions.max_color_attachments);
            self.driver_result()?;
            return Err(error);
        }
        if let Some(attachment) = attachment {
            self.objects.retain(attachment.id, attachment.kind)?;
        }
        self.objects
            .get_mut(self.framebuffer, Kind::Framebuffer)?
            .framebuffer_attachments = updated;
        if let Some(old) = previous.get(&point) {
            self.objects.release(old.id);
        }
        Ok(())
    }

    pub(super) fn detach_current_resource(&mut self, id: u32, kind: Kind) -> Result<()> {
        if self.options.api == super::ApiVersion::Two {
            return self.core_detach_resource(id, kind);
        }
        if self.framebuffer == 0 || id == 0 {
            return Ok(());
        }
        let entries = &mut self
            .objects
            .get_mut(self.framebuffer, Kind::Framebuffer)?
            .framebuffer_attachments;
        let removed: Vec<_> = entries
            .iter()
            .filter_map(|(&point, entry)| (entry.id == id && entry.kind == kind).then_some(point))
            .collect();
        if removed.is_empty() {
            return Ok(());
        }
        for point in &removed {
            entries.remove(point);
        }
        apply(entries, self.extensions.max_color_attachments);
        self.driver_result()?;
        for _ in removed {
            self.objects.release(id);
        }
        Ok(())
    }
}

/// The kind and image target of a WebGL1 attachment, which has level zero only.
fn legacy_attachment_source(c: &Command) -> Result<(Kind, u32)> {
    let target = c.u(2)?;
    if c.op != "framebufferTexture2D" {
        return if target == gl::RENDERBUFFER {
            Ok((Kind::Renderbuffer, target))
        } else {
            Err(gl::INVALID_ENUM)
        };
    }
    super::texture_targets::image_slot(target)?;
    if c.n(4)? != 0 {
        return Err(gl::INVALID_VALUE);
    }
    Ok((Kind::Texture, target))
}

fn apply(entries: &HashMap<u32, Attachment>, color_count: u32) {
    // GLES2 WebGL compatibility also retains distinct logical native slots.
    // Apply each exact assignment without clearing a separate surviving image
    // when removing a combined depth/stencil attachment.
    let colors = (0..color_count.max(1)).map(|index| {
        let point = gl::COLOR_ATTACHMENT0 + index;
        (point, entries.get(&point))
    });
    for (point, entry) in colors.chain([
        (gl::DEPTH_ATTACHMENT, entries.get(&gl::DEPTH_ATTACHMENT)),
        (gl::STENCIL_ATTACHMENT, entries.get(&gl::STENCIL_ATTACHMENT)),
        (
            DEPTH_STENCIL_ATTACHMENT,
            entries.get(&DEPTH_STENCIL_ATTACHMENT),
        ),
    ]) {
        unsafe {
            if let Some(entry) = entry
                && entry.kind == Kind::Texture
            {
                gl::FramebufferTexture2D(gl::FRAMEBUFFER, point, entry.target, entry.native, 0);
            } else {
                gl::FramebufferRenderbuffer(
                    gl::FRAMEBUFFER,
                    point,
                    gl::RENDERBUFFER,
                    entry.map_or(0, |entry| entry.native),
                );
            }
        }
    }
}
