//! Sampler state belongs to opaque context objects and independent texture units.
use super::core_entries::CoreEntries;
use super::texture_capabilities::TextureCapability;
use super::{ApiVersion, Command, Kind, Result, WebGl, gl};
use serde_json::{Value, json};

const TEXTURE_MAX_ANISOTROPY: u32 = 0x84fe;

impl WebGl {
    pub(super) fn sampler_command(&mut self, c: &Command) -> Result<Value> {
        if self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_OPERATION);
        }
        match c.op.as_str() {
            "createSampler" => self.create_sampler(),
            "isSampler" => {
                let id = c.u(0)?;
                Ok(json!(self.objects.get(id, Kind::Sampler).is_ok()))
            }
            "bindSampler" => self.bind_sampler(c),
            "deleteSampler" => self.delete_sampler(c),
            "getSamplerParameter" => self.sampler_parameter(c),
            _ => self.set_sampler_parameter(c),
        }
    }

    fn sampler_entries(&self) -> Result<&CoreEntries> {
        self.core.as_ref().ok_or(gl::INVALID_OPERATION)
    }

    fn create_sampler(&mut self) -> Result<Value> {
        let mut name = 0;
        unsafe { (self.sampler_entries()?.gen_samplers)(1, &mut name) };
        self.adopt_object(Kind::Sampler, name).map(|id| json!(id))
    }

    fn bind_sampler(&mut self, c: &Command) -> Result<Value> {
        let unit = c.u(0)? as usize;
        if unit >= self.samplers.len() {
            return Err(gl::INVALID_VALUE);
        }
        let id = c.u(1)?;
        let native = self.objects.name(id, Kind::Sampler)?;
        unsafe { (self.sampler_entries()?.bind_sampler)(unit as u32, native) };
        self.driver_result()?;
        self.samplers[unit] = id;
        Ok(Value::Null)
    }

    fn delete_sampler(&mut self, c: &Command) -> Result<Value> {
        let id = c.u(0)?;
        if id == 0 {
            return Ok(Value::Null);
        }
        self.objects.get(id, Kind::Sampler)?;
        let function = self.sampler_entries()?.bind_sampler;
        for (unit, binding) in self.samplers.iter_mut().enumerate() {
            if *binding == id {
                unsafe { function(unit as u32, 0) };
                *binding = 0;
            }
        }
        self.objects.delete(id, Kind::Sampler)?;
        self.driver_reply()
    }

    /// The driver's sampler and the parameter that a command names.
    fn sampler_target(&self, c: &Command) -> Result<(u32, u32)> {
        let name = self.objects.get(c.u(0)?, Kind::Sampler)?.native;
        let pname = c.u(1)?;
        let anisotropy = pname == TEXTURE_MAX_ANISOTROPY
            && self
                .extensions
                .textures
                .enabled(TextureCapability::Anisotropy);
        if !anisotropy
            && ![
                gl::TEXTURE_MIN_FILTER,
                gl::TEXTURE_MAG_FILTER,
                gl::TEXTURE_WRAP_S,
                gl::TEXTURE_WRAP_T,
                0x8072,
                0x813a,
                0x813b,
                0x884c,
                0x884d,
            ]
            .contains(&pname)
        {
            return Err(gl::INVALID_ENUM);
        }
        Ok((name, pname))
    }

    fn set_sampler_parameter(&mut self, c: &Command) -> Result<Value> {
        let (name, pname) = self.sampler_target(c)?;
        let core = self.sampler_entries()?;
        match c.op.as_str() {
            "samplerParameteri" => unsafe { (core.sampler_integer)(name, pname, c.n(2)?) },
            "samplerParameterf" => unsafe { (core.sampler_float)(name, pname, c.float(0)?) },
            _ => return Err(gl::INVALID_OPERATION),
        }
        self.driver_reply()
    }

    fn sampler_parameter(&mut self, c: &Command) -> Result<Value> {
        let (name, pname) = self.sampler_target(c)?;
        let core = self.sampler_entries()?;
        let value = if [0x813a, 0x813b, TEXTURE_MAX_ANISOTROPY].contains(&pname) {
            let mut value = 0.;
            unsafe { (core.sampler_float_query)(name, pname, &mut value) };
            super::float_values::encode(value)
        } else {
            let mut value = 0;
            unsafe { (core.sampler_integer_query)(name, pname, &mut value) };
            json!(value)
        };
        self.driver_result()?;
        Ok(value)
    }
}
