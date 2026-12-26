//! Shader and program commands: typed ownership, linkage and public queries.
use super::{Command, Kind, MAX_SHADER_BYTES, MAX_SHADER_SOURCE_BYTES, Result, WebGl, gl, json};
use serde_json::Value;
use std::{ffi::CString, ptr};

/// Of `KHR_parallel_shader_compile`; asked for without waiting.
const COMPLETION_STATUS: u32 = 0x91b1;

impl WebGl {
    pub(super) fn shader_command(&mut self, c: &Command) -> Result<Value> {
        match c.op.as_str() {
            "useProgram" => self.use_program(c),
            "shaderSource" => self.shader_source(c),
            "compileShader" => self.compile_shader(c),
            "attachShader" | "detachShader" => self.change_attached_shader(c),
            "linkProgram" => self.link_program(c),
            "validateProgram" => self.validate_native_program(c),
            "bindAttribLocation" => self.bind_attribute_location(c),
            _ => self.shader_query(c),
        }
    }

    fn shader_query(&mut self, c: &Command) -> Result<Value> {
        match c.op.as_str() {
            "getShaderParameter" => self.shader_parameter(c),
            "getProgramParameter" => self.program_parameter(c),
            "getShaderInfoLog" | "getProgramInfoLog" => self.shader_log(c),
            "getAttribLocation" => self.attribute_location(c),
            _ => Err(gl::INVALID_OPERATION),
        }
    }

    fn use_program(&mut self, c: &Command) -> Result<Value> {
        let feedback = self.transform_feedback.current();
        if feedback.active && !feedback.paused {
            return Err(gl::INVALID_OPERATION);
        }
        let id = c.u(0)?;
        let program = self.objects.name(id, Kind::Program)?;
        unsafe {
            gl::UseProgram(program);
        }
        self.driver_result()?;
        self.objects.switch_program(self.program, id)?;
        self.program = id;
        self.driver_reply()
    }

    fn shader_source(&mut self, c: &Command) -> Result<Value> {
        let id = c.u(0)?;
        let shader = self.objects.get(id, Kind::Shader)?.native;
        if c.text.len() > MAX_SHADER_SOURCE_BYTES || c.text.contains('\0') {
            return Err(gl::INVALID_VALUE);
        }
        let reservation =
            self.prepare_object_storage(id, Kind::Shader, c.text.len() + MAX_SHADER_BYTES)?;
        let source = CString::new(c.text.as_str()).map_err(|_| gl::INVALID_VALUE)?;
        let pointer = source.as_ptr();
        unsafe {
            gl::ShaderSource(shader, 1, &pointer, ptr::null());
        }
        self.driver_result()?;
        self.commit_object_storage(reservation)?;
        self.objects.get_mut(id, Kind::Shader)?.bytes = c.text.as_bytes().to_vec();
        self.driver_reply()
    }

    fn compile_shader(&mut self, c: &Command) -> Result<Value> {
        let id = c.u(0)?;
        let object = self.objects.get(id, Kind::Shader)?;
        let shader = object.native;
        let source = String::from_utf8_lossy(&object.bytes).into_owned();
        let mut kind = 0;
        unsafe {
            gl::GetShaderiv(shader, gl::SHADER_TYPE, &mut kind);
        }
        let translated = self.translate_shader(kind as u32, &source);
        let translated_bytes = translated.as_ref().map(String::len).unwrap_or(0);
        let capacity = source.len() + MAX_SHADER_BYTES + translated_bytes;
        let reservation = self.prepare_object_storage(id, Kind::Shader, capacity)?;
        let (driver_source, log) = translated.map_or_else(
            // Compile invalid ESSL as well, so native linkage cannot reuse
            // an earlier successful shader after validation has failed.
            |log| ("!".to_owned(), log),
            |source| (source, String::new()),
        );
        let source = CString::new(driver_source).map_err(|_| gl::INVALID_VALUE)?;
        let pointer = source.as_ptr();
        self.prepare_compiler_event(true, id)?;
        unsafe {
            gl::ShaderSource(shader, 1, &pointer, ptr::null());
            gl::CompileShader(shader);
        }
        self.driver_result()?;
        self.commit_object_storage(reservation)?;
        self.objects.get_mut(id, Kind::Shader)?.shader_log = log;
        self.record_compiler_event(true, id, shader)?;
        self.driver_reply()
    }

    fn change_attached_shader(&mut self, c: &Command) -> Result<Value> {
        let [program_id, shader_id] = c.unsigned(0)?;
        let program = self.objects.get(program_id, Kind::Program)?.native;
        let shader = self.objects.get(shader_id, Kind::Shader)?.native;
        let attach = c.op == "attachShader";
        unsafe {
            if attach {
                gl::AttachShader(program, shader);
            } else {
                gl::DetachShader(program, shader);
            }
        }
        self.driver_result()?;
        if attach {
            self.objects.attach(program_id, shader_id)?;
        } else {
            self.objects.detach(program_id, shader_id)?;
        }
        self.driver_reply()
    }

    fn link_program(&mut self, c: &Command) -> Result<Value> {
        let id = c.u(0)?;
        self.validate_transform_program_link(id)?;
        let program = self.objects.begin_link(id)?;
        // Reflection belongs to the invocation generation, not the
        // retained executable of a failed/pending relink.
        self.uniform_reflection.remove(id);
        self.attribute_reflection.remove(id);
        self.submit_program_link(id, program)?;
        self.driver_reply()
    }

    fn validate_native_program(&mut self, c: &Command) -> Result<Value> {
        let program = self.objects.get(c.u(0)?, Kind::Program)?.native;
        unsafe { gl::ValidateProgram(program) };
        self.driver_reply()
    }

    fn shader_parameter(&mut self, c: &Command) -> Result<Value> {
        let pname = c.u(1)?;
        if ![gl::SHADER_TYPE, gl::DELETE_STATUS, gl::COMPILE_STATUS].contains(&pname)
            && !self.completion_query(pname)
        {
            return Err(gl::INVALID_ENUM);
        }
        let shader = self.objects.get(c.u(0)?, Kind::Shader)?.native;
        let mut value = 0;
        unsafe {
            gl::GetShaderiv(shader, pname, &mut value);
        }
        self.driver_result()?;
        Ok(status_value(pname, value))
    }

    fn program_parameter(&mut self, c: &Command) -> Result<Value> {
        let pname = c.u(1)?;
        let completion = self.completion_query(pname);
        if !completion && !self.program_parameter_allowed(pname) {
            return Err(gl::INVALID_ENUM);
        }
        let id = c.u(0)?;
        let program = self.objects.get(id, Kind::Program)?.native;
        if completion {
            self.progress_program_links(1)?;
            if self.pending_links.contains(id) {
                return Ok(json!(false));
            }
        }
        let mut value = 0;
        unsafe {
            gl::GetProgramiv(program, pname, &mut value);
        }
        self.driver_result()?;
        Ok(status_value(pname, value))
    }

    fn completion_query(&self, pname: u32) -> bool {
        pname == COMPLETION_STATUS && self.extensions.parallel_compile
    }

    fn program_parameter_allowed(&self, pname: u32) -> bool {
        let core =
            self.options.api == super::ApiVersion::Two && [0x8a36, 0x8c7f, 0x8c83].contains(&pname);
        core || [
            gl::DELETE_STATUS,
            gl::LINK_STATUS,
            gl::VALIDATE_STATUS,
            gl::ATTACHED_SHADERS,
            gl::ACTIVE_ATTRIBUTES,
            gl::ACTIVE_UNIFORMS,
        ]
        .contains(&pname)
    }

    fn attribute_location(&mut self, c: &Command) -> Result<Value> {
        let program = self.objects.get(c.u(0)?, Kind::Program)?.native;
        let name = super::shader_names::location(&c.text, self.options.api)?;
        super::shader_names::linked(program)?;
        // Built-ins may be reflected by ANGLE but have no author
        // location. A query is not an attempt to bind a reserved name.
        if super::shader_names::reserved(&c.text) {
            return Ok(json!(-1));
        }
        let location = unsafe { gl::GetAttribLocation(program, name.as_ptr()) };
        self.driver_result()?;
        Ok(json!(location))
    }

    fn bind_attribute_location(&mut self, c: &Command) -> Result<Value> {
        let program = self.objects.get(c.u(0)?, Kind::Program)?.native;
        let name = super::shader_names::location(&c.text, self.options.api)?;
        let index = c.u(1)?;
        if index as usize >= self.attributes.len() {
            return Err(gl::INVALID_VALUE);
        }
        if super::shader_names::reserved(&c.text) {
            return Err(gl::INVALID_OPERATION);
        }
        unsafe {
            gl::BindAttribLocation(program, index, name.as_ptr());
        }
        self.driver_reply()
    }
}

/// Statuses are booleans to the page, the other parameters numbers.
fn status_value(pname: u32, value: i32) -> Value {
    if [
        gl::DELETE_STATUS,
        gl::COMPILE_STATUS,
        gl::LINK_STATUS,
        gl::VALIDATE_STATUS,
        COMPLETION_STATUS,
    ]
    .contains(&pname)
    {
        json!(value != 0)
    } else {
        json!(value)
    }
}
