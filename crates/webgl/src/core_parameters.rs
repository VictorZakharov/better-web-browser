//! GLES3 capabilities use fixed scalar types; pointer-valued state stays private.
use super::objects::binding_value;
use super::{ApiVersion, Result, WebGl, gl, json};
use serde_json::Value;

const TRANSFORM_FEEDBACK_BINDING: u32 = 0x8e25;
const TRANSFORM_FEEDBACK_ACTIVE: u32 = 0x8e24;
const TRANSFORM_FEEDBACK_PAUSED: u32 = 0x8e23;
const MAX_CLIENT_WAIT_TIMEOUT: u32 = 0x9247;
const SAMPLER_BINDING: u32 = 0x8919;
const TEXTURE_BINDING_3D: u32 = 0x806a;
const TEXTURE_BINDING_2D_ARRAY: u32 = 0x8c1d;
const MAX_ELEMENT_INDEX: u32 = 0x8d6b;
const RASTERIZER_DISCARD: u32 = 0x8c89;

/// Limits that the driver only reports in 64 bits.
const INTEGERS_64: [u32; 4] = [0x8a30, 0x8a31, 0x8a33, 0x9111];
const INTEGERS: [u32; 28] = [
    0x0d02, 0x0d03, 0x0d04, 0x0cf2, 0x0cf3, 0x0cf4, 0x806d, 0x806e, 0x8073,
    0x88ff, // 3D texture size, array texture layers
    0x80e8, 0x80e9, // recommended element/vertex counts
    0x8b4a, 0x8b49, 0x8b4b, // vertex/fragment/varying components
    0x8a2b, 0x8a2d, 0x8a2e, 0x8a2f, 0x8a34, // uniform blocks/bindings/alignment
    0x8904, 0x8905, // legal program texel offsets, signed
    0x8c80, 0x8c8a, 0x8c8b, // transform feedback limits
    0x8d57, // samples
    0x9122, 0x9125, // vertex output / fragment input components
];

impl WebGl {
    pub(super) fn core_parameter(&mut self, pname: u32) -> Result<Option<Value>> {
        let state = [
            TEXTURE_BINDING_3D,
            TEXTURE_BINDING_2D_ARRAY,
            TRANSFORM_FEEDBACK_BINDING,
            TRANSFORM_FEEDBACK_ACTIVE,
            TRANSFORM_FEEDBACK_PAUSED,
            MAX_CLIENT_WAIT_TIMEOUT,
            SAMPLER_BINDING,
            MAX_ELEMENT_INDEX,
            RASTERIZER_DISCARD,
        ]
        .contains(&pname);
        let integer64 = INTEGERS_64.contains(&pname);
        if !state && !integer64 && !INTEGERS.contains(&pname) {
            return Ok(None);
        }
        if self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_ENUM);
        }
        if state {
            self.core_state(pname).map(Some)
        } else if integer64 {
            self.core_integer64(pname).map(Some)
        } else {
            self.core_integer(pname).map(Some)
        }
    }

    fn core_state(&self, pname: u32) -> Result<Value> {
        let feedback = &self.transform_feedback;
        Ok(match pname {
            TEXTURE_BINDING_3D => binding_value(self.textures[self.texture_unit][2]),
            TEXTURE_BINDING_2D_ARRAY => binding_value(self.textures[self.texture_unit][3]),
            TRANSFORM_FEEDBACK_BINDING => binding_value(feedback.bound),
            TRANSFORM_FEEDBACK_ACTIVE => json!(feedback.current().active),
            TRANSFORM_FEEDBACK_PAUSED => json!(feedback.current().paused),
            // WebGL explicitly permits zero to protect the main-thread budget.
            MAX_CLIENT_WAIT_TIMEOUT => json!(0),
            SAMPLER_BINDING => binding_value(self.samplers[self.texture_unit]),
            RASTERIZER_DISCARD => json!(unsafe { gl::IsEnabled(pname) != 0 }),
            _ => {
                let core = self.core.as_ref().ok_or(gl::INVALID_OPERATION)?;
                json!(core.max_element_index)
            }
        })
    }

    fn core_integer64(&mut self, pname: u32) -> Result<Value> {
        let core = self.core.as_ref().ok_or(gl::INVALID_OPERATION)?;
        let mut value = 0i64;
        // SAFETY: only the fixed scalar capability enum list above.
        unsafe {
            (core.get_integer64)(pname, &mut value);
        }
        self.driver_result()?;
        Ok(json!(value))
    }

    fn core_integer(&mut self, pname: u32) -> Result<Value> {
        let value = self.native_integer(pname)?;
        Ok(json!(match pname {
            0x8073 => value.min(4096),
            // Allocation budgets constrain actual storage separately from this dimension cap.
            0x88ff => value.min(256),
            _ => value,
        }))
    }
}
