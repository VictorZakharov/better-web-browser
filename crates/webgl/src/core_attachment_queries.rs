//! Sized/layered framebuffer reflection returns browser identities, not native names.
use super::framebuffer_attachments::{Attachment, DEPTH_STENCIL_ATTACHMENT};
use super::{Command, Kind, Result, WebGl, gl, json};
use serde_json::Value;

pub(super) const TEXTURE_LAYER: u32 = 0x8cd4;
const COMPONENT_TYPE: u32 = 0x8211;

/// Everything WebGL2 reflects about an attachment.
pub(super) const REFLECTED: [u32; 13] = [
    gl::FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE,
    gl::FRAMEBUFFER_ATTACHMENT_OBJECT_NAME,
    gl::FRAMEBUFFER_ATTACHMENT_TEXTURE_LEVEL,
    gl::FRAMEBUFFER_ATTACHMENT_TEXTURE_CUBE_MAP_FACE,
    TEXTURE_LAYER,
    0x8210,
    COMPONENT_TYPE,
    0x8212,
    0x8213,
    0x8214,
    0x8215,
    0x8216,
    0x8217,
];

impl WebGl {
    pub(super) fn core_attachment_parameter(&mut self, c: &Command) -> Result<Value> {
        let target = c.u(0)?;
        let framebuffer = self.core_framebuffer_id(target)?;
        if framebuffer == 0 {
            return self.default_attachment_parameter(c);
        }
        let point = c.u(1)?;
        self.require_reflected_point(point)?;
        let pname = c.u(2)?;
        // WebGL2 explicitly rejects names outside its reflection table, even
        // when GLES would otherwise report an unattached image first.
        if !REFLECTED.contains(&pname) {
            return Err(gl::INVALID_ENUM);
        }
        let entry = self.core_attachment(framebuffer, point)?;
        if let Some(value) = browser_value(entry, pname)? {
            return Ok(value);
        }
        if point == DEPTH_STENCIL_ATTACHMENT && pname == COMPONENT_TYPE {
            return Err(gl::INVALID_OPERATION);
        }
        self.native_attachment_parameter(target, point, pname)
    }

    pub(super) fn native_attachment_parameter(
        &mut self,
        target: u32,
        point: u32,
        pname: u32,
    ) -> Result<Value> {
        let mut value = 0;
        unsafe {
            gl::GetFramebufferAttachmentParameteriv(target, point, pname, &mut value);
        }
        self.driver_result()?;
        Ok(json!(value))
    }

    fn require_reflected_point(&self, point: u32) -> Result<()> {
        let unavailable_color = (gl::COLOR_ATTACHMENT0..=gl::COLOR_ATTACHMENT0 + 31)
            .contains(&point)
            && !self.color_attachment_allowed(point);
        // The default framebuffer's points do not exist in an author's.
        if unavailable_color || [gl::BACK, 0x1801, 0x1802].contains(&point) {
            return Err(gl::INVALID_OPERATION);
        }
        self.require_attachment_point(point)
    }

    fn core_attachment(&self, framebuffer: u32, point: u32) -> Result<Option<&Attachment>> {
        let entries = &self
            .objects
            .get(framebuffer, Kind::Framebuffer)?
            .framebuffer_attachments;
        if point != DEPTH_STENCIL_ATTACHMENT {
            return Ok(entries.get(&point));
        }
        let depth = entries.get(&gl::DEPTH_ATTACHMENT);
        // WebGL2 overrides GLES's object comparison: different layers or
        // mip images of the same object still generate INVALID_OPERATION.
        // https://registry.khronos.org/webgl/specs/latest/2.0/#3.7.4
        if depth != entries.get(&gl::STENCIL_ATTACHMENT) {
            return Err(gl::INVALID_OPERATION);
        }
        Ok(depth)
    }
}

/// What the browser itself knows; everything else needs an attached image.
fn browser_value(entry: Option<&Attachment>, pname: u32) -> Result<Option<Value>> {
    let entry = match pname {
        gl::FRAMEBUFFER_ATTACHMENT_OBJECT_NAME => {
            return Ok(Some(entry.map_or(Value::Null, |entry| json!(entry.id))));
        }
        gl::FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE => {
            return Ok(Some(json!(entry.map_or(gl::NONE, Attachment::object_type))));
        }
        _ => entry.ok_or(gl::INVALID_OPERATION)?,
    };
    let value = match pname {
        gl::FRAMEBUFFER_ATTACHMENT_TEXTURE_LEVEL => entry.level,
        gl::FRAMEBUFFER_ATTACHMENT_TEXTURE_CUBE_MAP_FACE => entry.cube_face() as i32,
        TEXTURE_LAYER => entry.layer.unwrap_or(0),
        _ => return Ok(None),
    };
    if entry.kind != Kind::Texture {
        return Err(gl::INVALID_ENUM);
    }
    Ok(Some(json!(value)))
}
