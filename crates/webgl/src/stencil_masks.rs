//! GLES2's signed GetIntegerv saturates unsigned masks above i32::MAX.
//! Keep the exact successful author values, including across private clears.
use super::{Command, Result, WebGl, gl};

#[derive(Clone, Copy)]
pub(super) struct StencilMasks {
    pub write: [u32; 2],
    value: [u32; 2],
}

impl Default for StencilMasks {
    fn default() -> Self {
        Self {
            write: [u32::MAX; 2],
            value: [u32::MAX; 2],
        }
    }
}

impl StencilMasks {
    pub(super) fn query(&self, pname: u32) -> Option<u32> {
        match pname {
            gl::STENCIL_WRITEMASK => Some(self.write[0]),
            gl::STENCIL_BACK_WRITEMASK => Some(self.write[1]),
            gl::STENCIL_VALUE_MASK => Some(self.value[0]),
            gl::STENCIL_BACK_VALUE_MASK => Some(self.value[1]),
            _ => None,
        }
    }
}

/// Set the mask of the faces that `face` names.
fn remember(masks: &mut [u32; 2], face: u32, mask: u32) {
    if face != gl::BACK {
        masks[0] = mask;
    }
    if face != gl::FRONT {
        masks[1] = mask;
    }
}

fn require_face(face: u32) -> Result<()> {
    if ![gl::FRONT, gl::BACK, gl::FRONT_AND_BACK].contains(&face) {
        return Err(gl::INVALID_ENUM);
    }
    Ok(())
}

impl WebGl {
    pub(super) fn stencil_mask_command(&mut self, c: &Command) -> Result<()> {
        match c.op.as_str() {
            "stencilMask" => self.set_write_mask(gl::FRONT_AND_BACK, c.u(0)?),
            "stencilMaskSeparate" => self.set_write_mask(c.u(0)?, c.u(1)?),
            "stencilFunc" => self.set_stencil_function(c, gl::FRONT_AND_BACK, 0),
            _ => self.set_stencil_function(c, c.u(0)?, 1),
        }
    }

    fn set_write_mask(&mut self, face: u32, mask: u32) -> Result<()> {
        require_face(face)?;
        unsafe {
            gl::StencilMaskSeparate(face, mask);
        }
        self.driver_result()?;
        remember(&mut self.stencil_masks.write, face, mask);
        Ok(())
    }

    /// The function, reference and mask are the arguments from `first` on.
    fn set_stencil_function(&mut self, c: &Command, face: u32, first: usize) -> Result<()> {
        let mask = c.u(first + 2)?;
        require_face(face)?;
        let (function, reference) = (c.u(first)?, c.n(first + 1)?);
        unsafe {
            gl::StencilFuncSeparate(face, function, reference, mask);
        }
        self.driver_result()?;
        remember(&mut self.stencil_masks.value, face, mask);
        Ok(())
    }
}
