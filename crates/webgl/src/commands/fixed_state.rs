//! Fixed-function state. ANGLE validates the enums that are passed through unchecked.
use super::*;

impl WebGl {
    /// Commands that only change context state and have no reply.
    pub(super) fn dispatch_fixed_state(&mut self, c: &Command) -> Option<Result<Value>> {
        let applied = blend_state(c)
            .or_else(|| raster_state(c))
            .or_else(|| stencil_and_clear_state(c))
            .or_else(|| self.checked_state(c))?;
        Some(applied.and_then(|()| self.driver_reply()))
    }

    /// State whose arguments the browser checks or remembers itself.
    fn checked_state(&mut self, c: &Command) -> Option<Result<()>> {
        Some(match c.op.as_str() {
            "enable" | "disable" => self.set_capability(c),
            "stencilFunc" | "stencilFuncSeparate" | "stencilMask" | "stencilMaskSeparate" => {
                self.stencil_mask_command(c)
            }
            "viewport" | "scissor" => set_rectangle(c),
            "clear" => self.clear(c),
            "flush" | "finish" => {
                submit(c);
                Ok(())
            }
            "hint" => self.hint(c),
            _ => return None,
        })
    }

    pub(crate) fn capability_allowed(&self, capability: u32) -> bool {
        let rasterizer_discard = self.options.api == ApiVersion::Two && capability == 0x8c89;
        rasterizer_discard
            || [
                gl::BLEND,
                gl::CULL_FACE,
                gl::DEPTH_TEST,
                gl::DITHER,
                gl::POLYGON_OFFSET_FILL,
                gl::SAMPLE_ALPHA_TO_COVERAGE,
                gl::SAMPLE_COVERAGE,
                gl::SCISSOR_TEST,
                gl::STENCIL_TEST,
            ]
            .contains(&capability)
    }

    fn set_capability(&mut self, c: &Command) -> Result<()> {
        let capability = c.u(0)?;
        if !self.capability_allowed(capability) {
            return Err(gl::INVALID_ENUM);
        }
        unsafe {
            if c.op == "enable" {
                gl::Enable(capability);
            } else {
                gl::Disable(capability);
            }
        }
        Ok(())
    }

    fn clear(&mut self, c: &Command) -> Result<()> {
        let mask = c.u(0)?;
        if mask & !(gl::COLOR_BUFFER_BIT | gl::DEPTH_BUFFER_BIT | gl::STENCIL_BUFFER_BIT) != 0 {
            return Err(gl::INVALID_VALUE);
        }
        self.validate_framebuffer()?;
        unsafe {
            gl::Clear(mask);
        }
        Ok(())
    }

    fn hint(&mut self, c: &Command) -> Result<()> {
        let target = c.u(0)?;
        if target != gl::GENERATE_MIPMAP_HINT && !(target == 0x8b8b && self.extensions.derivatives)
        {
            return Err(gl::INVALID_ENUM);
        }
        let mode = c.u(1)?;
        unsafe {
            gl::Hint(target, mode);
        }
        Ok(())
    }
}

fn blend_state(c: &Command) -> Option<Result<()>> {
    Some(match c.op.as_str() {
        "blendFunc" => c
            .unsigned(0)
            .map(|[source, target]| unsafe { gl::BlendFunc(source, target) }),
        "blendFuncSeparate" => c
            .unsigned(0)
            .map(|[a, b, c, d]| unsafe { gl::BlendFuncSeparate(a, b, c, d) }),
        "blendEquation" => c.u(0).map(|mode| unsafe { gl::BlendEquation(mode) }),
        "blendEquationSeparate" => c
            .unsigned(0)
            .map(|[color, alpha]| unsafe { gl::BlendEquationSeparate(color, alpha) }),
        "blendColor" => c
            .floats()
            .map(|[r, g, b, a]| unsafe { gl::BlendColor(r, g, b, a) }),
        "colorMask" => c
            .flags(0)
            .map(|[r, g, b, a]| unsafe { gl::ColorMask(r, g, b, a) }),
        "sampleCoverage" => sample_coverage(c),
        _ => return None,
    })
}

fn raster_state(c: &Command) -> Option<Result<()>> {
    Some(match c.op.as_str() {
        "depthMask" => c.flags(0).map(|[write]| unsafe { gl::DepthMask(write) }),
        "depthFunc" => c.u(0).map(|function| unsafe { gl::DepthFunc(function) }),
        "depthRange" => c
            .floats()
            .map(|[near, far]| unsafe { gl::DepthRangef(near, far) }),
        "cullFace" => c.u(0).map(|face| unsafe { gl::CullFace(face) }),
        "frontFace" => c.u(0).map(|winding| unsafe { gl::FrontFace(winding) }),
        "polygonOffset" => c
            .floats()
            .map(|[factor, units]| unsafe { gl::PolygonOffset(factor, units) }),
        "lineWidth" => c.float(0).map(|width| unsafe { gl::LineWidth(width) }),
        _ => return None,
    })
}

fn stencil_and_clear_state(c: &Command) -> Option<Result<()>> {
    Some(match c.op.as_str() {
        "stencilOp" => c
            .unsigned(0)
            .map(|[fail, depth, pass]| unsafe { gl::StencilOp(fail, depth, pass) }),
        "stencilOpSeparate" => c.unsigned(0).map(|[face, fail, depth, pass]| unsafe {
            gl::StencilOpSeparate(face, fail, depth, pass);
        }),
        "clearColor" => c
            .floats()
            .map(|[r, g, b, a]| unsafe { gl::ClearColor(r, g, b, a) }),
        "clearDepth" => c.float(0).map(|depth| unsafe { gl::ClearDepthf(depth) }),
        "clearStencil" => c.n(0).map(|stencil| unsafe { gl::ClearStencil(stencil) }),
        _ => return None,
    })
}

fn submit(c: &Command) {
    unsafe {
        if c.op == "flush" {
            gl::Flush();
        } else {
            gl::Finish();
        }
    }
}

fn sample_coverage(c: &Command) -> Result<()> {
    let (value, [invert]) = (c.float(0)?, c.flags(0)?);
    unsafe {
        gl::SampleCoverage(value, invert);
    }
    Ok(())
}

fn set_rectangle(c: &Command) -> Result<()> {
    let [x, y, width, height] = c.signed(0)?;
    if width < 0 || height < 0 {
        return Err(gl::INVALID_VALUE);
    }
    unsafe {
        if c.op == "viewport" {
            gl::Viewport(x, y, width, height);
        } else {
            gl::Scissor(x, y, width, height);
        }
    }
    Ok(())
}
