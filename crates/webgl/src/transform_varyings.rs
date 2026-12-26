//! Link-time capture names remain owned C strings; reflection sizes are bounded.
use super::{ApiVersion, Command, Kind, Result, WebGl, gl};
use serde_json::{Value, json};
use std::ffi::CString;
const SEPARATE: u32 = 0x8c8d;
const INTERLEAVED: u32 = 0x8c8c;

/// The names to capture, as the driver takes them.
fn capture_names(text: &str, limit: usize) -> Result<Vec<CString>> {
    let names: Vec<String> = serde_json::from_str(text).map_err(|_| gl::INVALID_VALUE)?;
    if names.len() > limit || text.len() > super::MAX_SHADER_BYTES {
        return Err(gl::INVALID_VALUE);
    }
    names
        .into_iter()
        .map(|name| {
            // Capture names include built-in vertex outputs such as
            // gl_Position. ANGLE validates their link-time availability;
            // the reserved identifier rule for author declarations does
            // not prohibit selecting an existing built-in output.
            if name.len() > 1024 || !name.is_ascii() {
                return Err(gl::INVALID_VALUE);
            }
            CString::new(name).map_err(|_| gl::INVALID_VALUE)
        })
        .collect()
}

impl WebGl {
    pub(super) fn transform_varyings(&mut self, c: &Command) -> Result<Value> {
        if self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_OPERATION);
        }
        let native = self.objects.get(c.u(0)?, Kind::Program)?.native;
        if c.op == "transformFeedbackVaryings" {
            self.set_transform_varyings(c, native)
        } else {
            self.transform_varying(c, native)
        }
    }

    fn set_transform_varyings(&mut self, c: &Command, native: u32) -> Result<Value> {
        let mode = c.u(1)?;
        if ![INTERLEAVED, SEPARATE].contains(&mode) {
            return Err(gl::INVALID_ENUM);
        }
        let limit = if mode == SEPARATE {
            self.transform_feedback.count.min(64)
        } else {
            64
        };
        let names = capture_names(&c.text, limit)?;
        let pointers = names.iter().map(|name| name.as_ptr()).collect::<Vec<_>>();
        unsafe {
            (self.core.as_ref().unwrap().transform.varyings)(
                native,
                pointers.len() as i32,
                pointers.as_ptr(),
                mode,
            )
        };
        self.driver_reply()
    }

    fn transform_varying(&mut self, c: &Command, native: u32) -> Result<Value> {
        let index = c.u(1)?;
        let mut count = 0;
        let mut name_size = 0;
        unsafe {
            gl::GetProgramiv(native, 0x8c83, &mut count);
            gl::GetProgramiv(native, 0x8c76, &mut name_size);
        }
        self.driver_result()?;
        if index >= count.max(0) as u32 {
            return Err(gl::INVALID_VALUE);
        }
        if !(1..=1025).contains(&name_size) {
            return Err(gl::INVALID_OPERATION);
        }
        let mut name = vec![0u8; name_size as usize];
        let (mut length, mut size, mut kind) = (0, 0, 0);
        unsafe {
            (self.core.as_ref().unwrap().transform.varying)(
                native,
                index,
                name_size,
                &mut length,
                &mut size,
                &mut kind,
                name.as_mut_ptr().cast(),
            )
        };
        self.driver_result()?;
        if length < 0 || length >= name_size || size < 1 {
            return Err(gl::INVALID_OPERATION);
        }
        name.truncate(length as usize);
        Ok(json!({"name":String::from_utf8_lossy(&name), "size":size, "type":kind}))
    }
}
