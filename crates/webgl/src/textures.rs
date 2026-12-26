//! Texture bindings, sampling parameters and pixel-store state.
use super::texture_capabilities::TextureCapability;
use super::{Command, Kind, Result, WebGl, gl, json};
use serde_json::Value;

const TEXTURE_MAX_ANISOTROPY: u32 = 0x84fe;
const MAX_TEXTURE_MAX_ANISOTROPY: u32 = 0x84ff;

impl WebGl {
    pub(super) fn texture_command(&mut self, c: &Command, bytes: Option<&[u8]>) -> Result<Value> {
        match c.op.as_str() {
            "bindTexture" => self.bind_texture(c),
            "activeTexture" => self.activate_texture_unit(c),
            "texImage2D" | "texSubImage2D" => self.upload_texture(c, bytes),
            "texParameteri" | "texParameterf" => self.set_texture_parameter(c),
            "getTexParameter" => self.texture_parameter(c),
            "generateMipmap" => self.generate_mipmap(c),
            "pixelStorei" => self.set_pixel_store(c),
            "deleteTexture" => self.delete_texture(c),
            _ => Err(gl::INVALID_OPERATION),
        }
    }

    fn upload_texture(&mut self, c: &Command, bytes: Option<&[u8]>) -> Result<Value> {
        if self.options.api == super::ApiVersion::Two {
            self.core_texture_upload(c, bytes)
        } else {
            self.legacy_texture_upload(c, bytes)
        }
    }

    fn delete_texture(&mut self, c: &Command) -> Result<Value> {
        let id = c.u(0)?;
        if id == 0 {
            return Ok(Value::Null);
        }
        for (index, unit) in self.textures.iter_mut().enumerate() {
            for (slot, binding) in unit.iter_mut().enumerate() {
                if *binding == id {
                    *binding = 0;
                    unsafe {
                        gl::ActiveTexture(gl::TEXTURE0 + index as u32);
                        gl::BindTexture(super::texture_targets::target(slot), 0);
                    }
                }
            }
        }
        unsafe {
            gl::ActiveTexture(gl::TEXTURE0 + self.texture_unit as u32);
        }
        self.detach_current_resource(id, Kind::Texture)?;
        self.objects.delete(id, Kind::Texture)?;
        self.driver_reply()
    }

    fn activate_texture_unit(&mut self, c: &Command) -> Result<Value> {
        let unit = c.u(0)?.checked_sub(gl::TEXTURE0).ok_or(gl::INVALID_ENUM)? as usize;
        if unit >= self.textures.len() {
            return Err(gl::INVALID_ENUM);
        }
        unsafe {
            gl::ActiveTexture(gl::TEXTURE0 + unit as u32);
        }
        self.driver_result()?;
        self.texture_unit = unit;
        self.driver_reply()
    }

    fn bind_texture(&mut self, c: &Command) -> Result<Value> {
        let target = c.u(0)?;
        let slot = self.texture_slot(target)?;
        let id = c.u(1)?;
        if id != 0 {
            self.claim_texture_target(id, target)?;
        }
        let native = self.objects.name(id, Kind::Texture)?;
        unsafe {
            gl::BindTexture(target, native);
        }
        self.driver_result()?;
        self.textures[self.texture_unit][slot] = id;
        self.driver_reply()
    }

    /// The first binding fixes the target of a texture.
    fn claim_texture_target(&mut self, id: u32, target: u32) -> Result<()> {
        let object = self.objects.get_mut(id, Kind::Texture)?;
        if object.pending_delete || ![0, target].contains(&object.buffer_target) {
            return Err(gl::INVALID_OPERATION);
        }
        object.buffer_target = target;
        Ok(())
    }

    fn set_texture_parameter(&mut self, c: &Command) -> Result<Value> {
        let target = c.u(0)?;
        self.texture_slot(target)?;
        let pname = c.u(1)?;
        if !self.texture_parameter_allowed(pname) {
            return Err(gl::INVALID_ENUM);
        }
        if pname == TEXTURE_MAX_ANISOTROPY {
            self.set_anisotropy(c, target)?;
        } else if c.op == "texParameterf" {
            let value = c.float(0)?;
            unsafe { gl::TexParameterf(target, pname, value) };
        } else {
            let value = c.n(2)?;
            unsafe { gl::TexParameteri(target, pname, value) };
        }
        self.driver_reply()
    }

    fn set_anisotropy(&mut self, c: &Command, target: u32) -> Result<()> {
        let value = if c.op == "texParameterf" {
            c.float(0)?
        } else {
            c.n(2)? as f32
        };
        let mut maximum = 0.0;
        unsafe {
            gl::GetFloatv(MAX_TEXTURE_MAX_ANISOTROPY, &mut maximum);
        }
        self.driver_result()?;
        // EXT permits implementation clamping. ANGLE's WebGL mode
        // rejects values above its limit, so clamp at our boundary
        // without changing the specified error for values below 1.
        let value = if value > maximum { maximum } else { value };
        unsafe {
            gl::TexParameterf(target, TEXTURE_MAX_ANISOTROPY, value);
        }
        Ok(())
    }

    fn texture_parameter(&mut self, c: &Command) -> Result<Value> {
        let target = c.u(0)?;
        self.texture_slot(target)?;
        let pname = c.u(1)?;
        // Immutability is reflected, but no parameter to set.
        let immutable =
            self.options.api == super::ApiVersion::Two && [0x912f, 0x82df].contains(&pname);
        if !immutable && !self.texture_parameter_allowed(pname) {
            return Err(gl::INVALID_ENUM);
        }
        if [0x813a, 0x813b, TEXTURE_MAX_ANISOTROPY].contains(&pname) {
            let mut value = 0.0;
            unsafe {
                gl::GetTexParameterfv(target, pname, &mut value);
            }
            self.driver_result()?;
            return Ok(json!(value));
        }
        let mut value = 0;
        unsafe {
            gl::GetTexParameteriv(target, pname, &mut value);
        }
        self.driver_result()?;
        Ok(if pname == 0x912f {
            json!(value != 0)
        } else {
            json!(value)
        })
    }

    fn generate_mipmap(&mut self, c: &Command) -> Result<Value> {
        if self.options.api == super::ApiVersion::Two {
            return self.core_generate_mipmap(c);
        }
        let target = c.u(0)?;
        let slot = texture_slot(target)?;
        let id = self.textures[self.texture_unit][slot];
        if self
            .objects
            .get(id, Kind::Texture)?
            .texture_images
            .iter()
            .any(|((_, level), (format, _))| {
                *level == 0
                    && (super::depth_textures::is_depth(*format)
                        || super::texture_color_space::is_srgb(*format)
                        || super::compressed_formats::format(*format).is_ok())
            })
        {
            return Err(gl::INVALID_OPERATION);
        }
        self.generate_legacy_mips(target, slot, id)
    }

    fn set_pixel_store(&mut self, c: &Command) -> Result<Value> {
        let pname = c.u(0)?;
        let extended = super::pixel_layout::extended_parameter(pname);
        if extended && self.options.api != super::ApiVersion::Two
            || !extended && ![gl::PACK_ALIGNMENT, gl::UNPACK_ALIGNMENT].contains(&pname)
        {
            return Err(gl::INVALID_ENUM);
        }
        let value = c.n(1)?;
        let valid = if extended {
            value >= 0
        } else {
            [1, 2, 4, 8].contains(&value)
        };
        if !valid {
            return Err(gl::INVALID_VALUE);
        }
        unsafe {
            gl::PixelStorei(pname, value);
        }
        self.driver_reply()
    }

    fn texture_parameter_allowed(&self, pname: u32) -> bool {
        if self.options.api == super::ApiVersion::Two
            && [0x8072, 0x813a, 0x813b, 0x813c, 0x813d, 0x884c, 0x884d].contains(&pname)
        {
            return true;
        }
        [
            gl::TEXTURE_MIN_FILTER,
            gl::TEXTURE_MAG_FILTER,
            gl::TEXTURE_WRAP_S,
            gl::TEXTURE_WRAP_T,
        ]
        .contains(&pname)
            || pname == TEXTURE_MAX_ANISOTROPY
                && self
                    .extensions
                    .textures
                    .enabled(TextureCapability::Anisotropy)
    }
}

pub(super) fn texture_slot(target: u32) -> Result<usize> {
    match target {
        gl::TEXTURE_2D => Ok(0),
        gl::TEXTURE_CUBE_MAP => Ok(1),
        _ => Err(gl::INVALID_ENUM),
    }
}
pub(super) fn pixel_size(
    width: usize,
    height: usize,
    bpp: usize,
    alignment: usize,
) -> Result<usize> {
    if width == 0 || height == 0 {
        return Ok(0);
    }
    if ![1, 2, 4, 8].contains(&alignment) {
        return Err(gl::INVALID_VALUE);
    }
    let row = width.checked_mul(bpp).ok_or(gl::OUT_OF_MEMORY)?;
    let stride = row.checked_add(alignment - 1).ok_or(gl::OUT_OF_MEMORY)? / alignment * alignment;
    stride
        .checked_mul(height - 1)
        .and_then(|n| n.checked_add(row))
        .ok_or(gl::OUT_OF_MEMORY)
}
