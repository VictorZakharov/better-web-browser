//! Read-only GLES queries use a closed list with statically sized out-parameters.
use super::{Command, Kind, MAX_SHADER_BYTES, Result, WebGl, gl, json};
use serde_json::Value;

type DescribeActive =
    unsafe extern "system" fn(u32, u32, i32, *mut i32, *mut i32, *mut u32, *mut i8);

impl WebGl {
    pub(super) fn query_command(&mut self, c: &Command, input: Option<&[u8]>) -> Result<Value> {
        match c.op.as_str() {
            "getParameter" => self.parameter(c.u(0)?),
            "isEnabled" => self.capability_enabled(c),
            "getBufferParameter" => self.buffer_parameter(c),
            "readPixels" => self.read_pixels(c, input).map(|bytes| json!(bytes)),
            "getVertexAttrib" | "getVertexAttribOffset" => self.vertex_attribute_query(c),
            _ => self.program_query(c),
        }
    }

    fn program_query(&mut self, c: &Command) -> Result<Value> {
        match c.op.as_str() {
            "getActiveUniform" => {
                self.active_variable(c, gl::ACTIVE_UNIFORMS, gl::GetActiveUniform)
            }
            "getActiveAttrib" => {
                self.active_variable(c, gl::ACTIVE_ATTRIBUTES, gl::GetActiveAttrib)
            }
            "getUniform" => self.get_uniform(c),
            "getAttachedShaders" => self.attached_shaders(c),
            "getShaderSource" => {
                let shader = self.objects.get(c.u(0)?, Kind::Shader)?;
                Ok(json!(String::from_utf8_lossy(&shader.bytes)))
            }
            "getShaderPrecisionFormat" => self.shader_precision(c),
            _ => Err(gl::INVALID_OPERATION),
        }
    }

    fn capability_enabled(&self, c: &Command) -> Result<Value> {
        let capability = c.u(0)?;
        if !self.capability_allowed(capability) {
            return Err(gl::INVALID_ENUM);
        }
        Ok(json!(unsafe { gl::IsEnabled(capability) != 0 }))
    }

    fn buffer_parameter(&mut self, c: &Command) -> Result<Value> {
        let target = c.u(0)?;
        self.bound_buffer(target)?;
        let pname = c.u(1)?;
        if ![gl::BUFFER_SIZE, gl::BUFFER_USAGE].contains(&pname) {
            return Err(gl::INVALID_ENUM);
        }
        let mut value = 0;
        unsafe {
            gl::GetBufferParameteriv(target, pname, &mut value);
        }
        self.driver_result()?;
        Ok(json!(value))
    }

    fn active_variable(
        &mut self,
        c: &Command,
        counter: u32,
        describe: DescribeActive,
    ) -> Result<Value> {
        let program = self.objects.get(c.u(0)?, Kind::Program)?.native;
        let index = c.u(1)?;
        let mut count = 0;
        unsafe {
            gl::GetProgramiv(program, counter, &mut count);
        }
        if index >= count.max(0) as u32 {
            return Err(gl::INVALID_VALUE);
        }
        let mut name = vec![0u8; MAX_SHADER_BYTES];
        let (mut written, mut size, mut kind) = (0, 0, 0);
        unsafe {
            describe(
                program,
                index,
                name.len() as i32,
                &mut written,
                &mut size,
                &mut kind,
                name.as_mut_ptr().cast(),
            );
        }
        self.driver_result()?;
        name.truncate((written.max(0) as usize).min(name.len()));
        let name = super::shader_validation::public_name(&String::from_utf8_lossy(&name));
        Ok(json!({"name":name, "size":size, "type":kind}))
    }

    fn shader_precision(&mut self, c: &Command) -> Result<Value> {
        let [shader, precision] = c.unsigned(0)?;
        if ![gl::VERTEX_SHADER, gl::FRAGMENT_SHADER].contains(&shader)
            || ![
                gl::LOW_FLOAT,
                gl::MEDIUM_FLOAT,
                gl::HIGH_FLOAT,
                gl::LOW_INT,
                gl::MEDIUM_INT,
                gl::HIGH_INT,
            ]
            .contains(&precision)
        {
            return Err(gl::INVALID_ENUM);
        }
        let mut range = [0; 2];
        let mut value = 0;
        unsafe {
            gl::GetShaderPrecisionFormat(shader, precision, range.as_mut_ptr(), &mut value);
        }
        self.driver_result()?;
        Ok(json!({"rangeMin":range[0], "rangeMax":range[1], "precision":value}))
    }

    fn attached_shaders(&mut self, c: &Command) -> Result<Value> {
        let program = self.objects.get(c.u(0)?, Kind::Program)?.native;
        let mut shaders = [0; 2];
        let mut count = 0;
        unsafe {
            gl::GetAttachedShaders(program, 2, &mut count, shaders.as_mut_ptr());
        }
        self.driver_result()?;
        Ok(json!(
            shaders[..count.clamp(0, 2) as usize]
                .iter()
                .filter_map(|n| self.objects.public_name(*n, Kind::Shader))
                .collect::<Vec<_>>()
        ))
    }
}
