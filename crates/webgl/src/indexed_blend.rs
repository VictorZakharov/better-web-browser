//! Per-output blend state stays owned by ANGLE, including global-state broadcasts.
//! WebGL extension revision 6: https://registry.khronos.org/webgl/extensions/OES_draw_buffers_indexed/
use super::indexed_blend_entries::Entries;
use super::{ApiVersion, Command, Result, WebGl, gl};
use serde_json::{Value, json};

#[cfg(test)]
mod tests;

pub(super) fn query_allowed(target: u32) -> bool {
    matches!(
        target,
        0x8009 | 0x883d | 0x80c8 | 0x80c9 | 0x80ca | 0x80cb | gl::COLOR_WRITEMASK
    )
}

impl WebGl {
    pub(super) fn indexed_blend_command(&mut self, c: &Command) -> Result<Value> {
        if self.options.api != ApiVersion::Two || !self.extensions.indexed_blend {
            return Err(gl::INVALID_OPERATION);
        }
        let entries = self
            .extensions
            .indexed_blend_entries
            .ok_or(gl::INVALID_OPERATION)?;
        let index = self.blend_output(c)?;
        if c.op == "getIndexedParameter" {
            let value = output_blend_value(&entries, c.u(0)?, index);
            self.driver_result()?;
            return Ok(value);
        }
        // SAFETY: closed signatures and index bound. Native WebGL compatibility
        // validates factors, equations and simultaneous constant-color/alpha use
        // across active draw buffers.
        unsafe {
            match c.op.as_str() {
                "enableiOES" => (entries.enable)(gl::BLEND, index),
                "disableiOES" => (entries.disable)(gl::BLEND, index),
                _ => set_output_blend(&entries, c, index)?,
            }
        }
        self.driver_reply()
    }

    /// The draw buffer a command names, after its target or capability.
    fn blend_output(&self, c: &Command) -> Result<u32> {
        let query = c.op == "getIndexedParameter";
        let toggle = matches!(c.op.as_str(), "enableiOES" | "disableiOES");
        let index = c.u(usize::from(query || toggle))?;
        if query && !query_allowed(c.u(0)?) || toggle && c.u(0)? != gl::BLEND {
            return Err(gl::INVALID_ENUM);
        }
        if index >= self.extensions.max_draw_buffers {
            return Err(gl::INVALID_VALUE);
        }
        Ok(index)
    }
}

/// SAFETY: `index` is a checked draw buffer of the current context.
unsafe fn set_output_blend(entries: &Entries, c: &Command, index: u32) -> Result<()> {
    unsafe {
        match c.op.as_str() {
            "blendEquationiOES" => (entries.equation)(index, c.u(1)?),
            "blendEquationSeparateiOES" => (entries.equation_separate)(index, c.u(1)?, c.u(2)?),
            "blendFunciOES" => (entries.function)(index, c.u(1)?, c.u(2)?),
            "blendFuncSeparateiOES" => {
                let [source, target, source_alpha, target_alpha] = c.unsigned(1)?;
                (entries.function_separate)(index, source, target, source_alpha, target_alpha);
            }
            "colorMaskiOES" => {
                let [red, green, blue, alpha] = c.flags(1)?;
                (entries.mask)(index, red, green, blue, alpha);
            }
            _ => return Err(gl::INVALID_OPERATION),
        }
    }
    Ok(())
}

fn output_blend_value(entries: &Entries, target: u32, index: u32) -> Value {
    // SAFETY: a closed list of targets with owned correctly sized output arrays.
    unsafe {
        if target == gl::COLOR_WRITEMASK {
            let mut mask = [0; 4];
            (entries.boolean)(target, index, mask.as_mut_ptr());
            json!(mask.map(|channel| channel != 0))
        } else {
            let mut value = 0;
            (entries.integer)(target, index, &mut value);
            json!(value)
        }
    }
}
