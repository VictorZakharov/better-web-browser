//! Reflection reports logical WebGL attachment identity, never a private GLES3
//! alias or a driver object name. Retained deleted resources keep their identity.
use super::framebuffer_attachments::{Attachment, DEPTH_STENCIL_ATTACHMENT};
use super::texture_capabilities::TextureCapability;
use super::texture_color_space::{COLOR_ENCODING, SRGB, is_srgb};
use super::texture_formats::COMPONENT_TYPE;
use super::{Command, Kind, Result, WebGl, gl, json};
use serde_json::Value;

const UNSIGNED_NORMALIZED: u32 = 0x8c17;

impl WebGl {
    pub(super) fn attachment_parameter(&self, c: &Command) -> Result<Value> {
        super::framebuffers::require_target(c, gl::FRAMEBUFFER)?;
        if self.framebuffer == 0 {
            return Err(gl::INVALID_OPERATION);
        }
        let [point, pname] = c.unsigned(1)?;
        self.require_attachment_point(point)?;
        if !self.attachment_parameter_allowed(pname) {
            return Err(gl::INVALID_ENUM);
        }
        if pname == COMPONENT_TYPE && point == DEPTH_STENCIL_ATTACHMENT {
            return Err(gl::INVALID_OPERATION);
        }
        if let Some(entry) = self.logical_attachment(point)? {
            return self.attachment_value(entry, point, pname);
        }
        match pname {
            gl::FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE => Ok(json!(gl::NONE)),
            gl::FRAMEBUFFER_ATTACHMENT_OBJECT_NAME => Ok(Value::Null),
            _ => Err(gl::INVALID_OPERATION),
        }
    }

    fn attachment_parameter_allowed(&self, pname: u32) -> bool {
        let textures = &self.extensions.textures;
        match pname {
            gl::FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE
            | gl::FRAMEBUFFER_ATTACHMENT_OBJECT_NAME
            | gl::FRAMEBUFFER_ATTACHMENT_TEXTURE_LEVEL
            | gl::FRAMEBUFFER_ATTACHMENT_TEXTURE_CUBE_MAP_FACE => true,
            COMPONENT_TYPE => textures.color_float(),
            COLOR_ENCODING => textures.enabled(TextureCapability::Srgb),
            _ => false,
        }
    }

    /// The image at `point`, where a combined attachment serves both of its parts.
    fn logical_attachment(&self, point: u32) -> Result<Option<&Attachment>> {
        let entries = &self
            .objects
            .get(self.framebuffer, Kind::Framebuffer)?
            .framebuffer_attachments;
        Ok(entries.get(&point).or_else(|| {
            [gl::DEPTH_ATTACHMENT, gl::STENCIL_ATTACHMENT]
                .contains(&point)
                .then(|| entries.get(&DEPTH_STENCIL_ATTACHMENT))
                .flatten()
        }))
    }

    fn attachment_value(&self, entry: &Attachment, point: u32, pname: u32) -> Result<Value> {
        match pname {
            gl::FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE => Ok(json!(entry.object_type())),
            gl::FRAMEBUFFER_ATTACHMENT_OBJECT_NAME => Ok(json!(entry.id)),
            gl::FRAMEBUFFER_ATTACHMENT_TEXTURE_LEVEL
            | gl::FRAMEBUFFER_ATTACHMENT_TEXTURE_CUBE_MAP_FACE => {
                if entry.kind != Kind::Texture {
                    return Err(gl::INVALID_ENUM);
                }
                let level = pname == gl::FRAMEBUFFER_ATTACHMENT_TEXTURE_LEVEL;
                Ok(json!(if level { 0 } else { entry.cube_face() }))
            }
            COLOR_ENCODING => self.color_encoding(entry),
            _ => Ok(json!(if self.is_float_attachment(entry)? {
                gl::FLOAT
            } else if point == gl::STENCIL_ATTACHMENT {
                gl::UNSIGNED_INT
            } else {
                UNSIGNED_NORMALIZED
            })),
        }
    }

    fn color_encoding(&self, entry: &Attachment) -> Result<Value> {
        let object = self.objects.get(entry.id, entry.kind)?;
        let format = if entry.kind == Kind::Texture {
            object
                .texture_images
                .get(&(entry.target, 0))
                .map_or(0, |image| image.0)
        } else {
            object.renderbuffer_format
        };
        Ok(json!(if is_srgb(format) { SRGB } else { gl::LINEAR }))
    }
}

impl Attachment {
    pub(super) fn object_type(&self) -> u32 {
        if self.kind == Kind::Texture {
            gl::TEXTURE
        } else {
            gl::RENDERBUFFER
        }
    }

    /// The attached cube map face, or zero for any other image.
    pub(super) fn cube_face(&self) -> u32 {
        if (gl::TEXTURE_CUBE_MAP_POSITIVE_X..=gl::TEXTURE_CUBE_MAP_NEGATIVE_Z)
            .contains(&self.target)
        {
            self.target
        } else {
            0
        }
    }
}
