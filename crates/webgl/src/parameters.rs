//! Closed-size WebGL state queries; native pointers never cross the bridge.
use super::objects::binding_value;
use super::texture_capabilities::TextureCapability;
use super::{ApiVersion, Result, WebGl, gl, json};
use serde_json::Value;

const MAX_ANISOTROPY: u32 = 0x84ff;
const DERIVATIVE_HINT: u32 = 0x8b8b;
const VERTEX_ARRAY_BINDING: u32 = 0x85b5;
const READ_TYPE: u32 = 0x8b9a;
const READ_FORMAT: u32 = 0x8b9b;

/// Parameters whose driver value is reported as one number, boolean or mask.
const INTEGERS: [u32; 43] = [
    gl::ACTIVE_TEXTURE,
    gl::MAX_VERTEX_ATTRIBS,
    gl::MAX_VERTEX_TEXTURE_IMAGE_UNITS,
    gl::MAX_TEXTURE_IMAGE_UNITS,
    gl::MAX_VERTEX_UNIFORM_VECTORS,
    gl::MAX_FRAGMENT_UNIFORM_VECTORS,
    gl::MAX_VARYING_VECTORS,
    gl::RED_BITS,
    gl::GREEN_BITS,
    gl::BLUE_BITS,
    gl::ALPHA_BITS,
    gl::DEPTH_BITS,
    gl::STENCIL_BITS,
    gl::SUBPIXEL_BITS,
    gl::PACK_ALIGNMENT,
    gl::UNPACK_ALIGNMENT,
    gl::CULL_FACE_MODE,
    gl::FRONT_FACE,
    gl::DEPTH_FUNC,
    gl::DEPTH_WRITEMASK,
    gl::BLEND_SRC_RGB,
    gl::BLEND_SRC_ALPHA,
    gl::BLEND_DST_RGB,
    gl::BLEND_DST_ALPHA,
    gl::BLEND_EQUATION_RGB,
    gl::BLEND_EQUATION_ALPHA,
    gl::STENCIL_CLEAR_VALUE,
    gl::STENCIL_FUNC,
    gl::STENCIL_REF,
    gl::STENCIL_VALUE_MASK,
    gl::STENCIL_WRITEMASK,
    gl::STENCIL_FAIL,
    gl::STENCIL_PASS_DEPTH_FAIL,
    gl::STENCIL_PASS_DEPTH_PASS,
    gl::STENCIL_BACK_FUNC,
    gl::STENCIL_BACK_REF,
    gl::STENCIL_BACK_VALUE_MASK,
    gl::STENCIL_BACK_WRITEMASK,
    gl::STENCIL_BACK_FAIL,
    gl::STENCIL_BACK_PASS_DEPTH_FAIL,
    gl::STENCIL_BACK_PASS_DEPTH_PASS,
    gl::SAMPLE_BUFFERS,
    gl::SAMPLES,
];

/// State queries use INVALID_OPERATION for an incomplete read surface;
/// actual readPixels retains INVALID_FRAMEBUFFER_OPERATION.
fn incomplete_as_operation(error: u32) -> u32 {
    if error == gl::INVALID_FRAMEBUFFER_OPERATION {
        gl::INVALID_OPERATION
    } else {
        error
    }
}

impl WebGl {
    pub(super) fn native_integer(&mut self, pname: u32) -> Result<i32> {
        let mut value = 0;
        // SAFETY: callers pass scalar parameters only.
        unsafe { gl::GetIntegerv(pname, &mut value) };
        self.driver_result()?;
        Ok(value)
    }

    pub(super) fn parameter(&mut self, pname: u32) -> Result<Value> {
        self.read_pair_parameter(pname)
            .or_else(|| self.core_framebuffer_parameter(pname).transpose())
            .or_else(|| self.core_parameter(pname).transpose())
            .or_else(|| self.core_buffer_parameter(pname).transpose())
            .or_else(|| self.draw_buffer_parameter(pname).transpose())
            .or_else(|| self.extension_parameter(pname))
            .or_else(|| self.size_limit(pname))
            .or_else(|| self.context_parameter(pname))
            .or_else(|| self.binding_parameter(pname))
            .or_else(|| self.float_parameter(pname))
            .unwrap_or_else(|| self.integer_parameter(pname))
    }

    fn read_pair_parameter(&mut self, pname: u32) -> Option<Result<Value>> {
        if ![READ_TYPE, READ_FORMAT].contains(&pname) {
            return None;
        }
        Some(if self.options.api == ApiVersion::Two {
            self.validate_read_framebuffer()
                .map_err(incomplete_as_operation)
                .and_then(|()| self.native_integer(pname))
                .map(|value| json!(value))
        } else {
            // Report the supported read pair for the currently bound color surface,
            // not a native optional packed format that the bridge cannot transport.
            self.color_read_type()
                .map_err(incomplete_as_operation)
                .map(|kind| json!(if pname == READ_TYPE { kind } else { gl::RGBA }))
        })
    }

    /// Parameters that exist once the page has enabled an extension.
    fn extension_parameter(&mut self, pname: u32) -> Option<Result<Value>> {
        let enabled = match pname {
            MAX_ANISOTROPY => self
                .extensions
                .textures
                .enabled(TextureCapability::Anisotropy),
            DERIVATIVE_HINT => self.extensions.derivatives,
            VERTEX_ARRAY_BINDING => self.vertex_arrays.default_native != 0,
            _ => return None,
        };
        Some(if !enabled {
            Err(gl::INVALID_ENUM)
        } else if pname == VERTEX_ARRAY_BINDING {
            Ok(json!(self.vertex_arrays.bound))
        } else if pname == DERIVATIVE_HINT {
            self.native_integer(pname).map(|hint| json!(hint))
        } else {
            self.maximum_anisotropy()
        })
    }

    fn maximum_anisotropy(&mut self) -> Result<Value> {
        let mut value = 0.0;
        unsafe {
            gl::GetFloatv(MAX_ANISOTROPY, &mut value);
        }
        self.driver_result()?;
        Ok(json!(value))
    }

    /// Dimensions the browser caps below what the driver would take.
    fn size_limit(&mut self, pname: u32) -> Option<Result<Value>> {
        if ![
            gl::MAX_TEXTURE_SIZE,
            gl::MAX_CUBE_MAP_TEXTURE_SIZE,
            gl::MAX_RENDERBUFFER_SIZE,
        ]
        .contains(&pname)
        {
            return None;
        }
        let limit = self.native_integer(pname);
        Some(limit.map(|limit| json!(limit.min(4096))))
    }

    /// Values the browser knows without asking the driver, and the switches.
    fn context_parameter(&self, pname: u32) -> Option<Result<Value>> {
        if let Some(mask) = self.stencil_masks.query(pname) {
            return Some(Ok(json!(mask)));
        }
        if self.framebuffer == 0 && self.lacks_default_bits(pname) {
            return Some(Ok(json!(0)));
        }
        Some(Ok(match pname {
            gl::MAX_COMBINED_TEXTURE_IMAGE_UNITS => json!(self.textures.len()),
            gl::VENDOR => json!("Breeze"),
            gl::RENDERER => json!("ANGLE WebGL renderer"),
            gl::VERSION => json!(self.options.api.version_string()),
            gl::SHADING_LANGUAGE_VERSION => json!(self.options.api.shader_version_string()),
            gl::COMPRESSED_TEXTURE_FORMATS => json!(self.extensions.compressed.formats()),
            _ => return self.capability_parameter(pname).map(Ok),
        }))
    }

    /// The private surface may have bits that the page did not ask for.
    fn lacks_default_bits(&self, pname: u32) -> bool {
        match pname {
            gl::ALPHA_BITS => !self.options.alpha,
            gl::DEPTH_BITS => !self.options.depth,
            gl::STENCIL_BITS => !self.options.stencil,
            _ => false,
        }
    }

    fn capability_parameter(&self, pname: u32) -> Option<Value> {
        // The core parameters answered for the rasterizer discard switch.
        self.capability_allowed(pname)
            .then(|| json!(unsafe { gl::IsEnabled(pname) != 0 }))
    }

    fn binding_parameter(&self, pname: u32) -> Option<Result<Value>> {
        let textures = &self.textures[self.texture_unit];
        let id = match pname {
            gl::ARRAY_BUFFER_BINDING => self.array_buffer,
            gl::ELEMENT_ARRAY_BUFFER_BINDING => self.element_buffer,
            gl::CURRENT_PROGRAM => self.program,
            gl::FRAMEBUFFER_BINDING => self.framebuffer,
            gl::RENDERBUFFER_BINDING => self.renderbuffer,
            gl::TEXTURE_BINDING_2D => textures[0],
            gl::TEXTURE_BINDING_CUBE_MAP => textures[1],
            _ => return None,
        };
        Some(Ok(binding_value(id)))
    }

    fn float_parameter(&mut self, pname: u32) -> Option<Result<Value>> {
        let count = match pname {
            gl::COLOR_CLEAR_VALUE | gl::BLEND_COLOR => 4,
            gl::DEPTH_RANGE | gl::ALIASED_LINE_WIDTH_RANGE | gl::ALIASED_POINT_SIZE_RANGE => 2,
            gl::DEPTH_CLEAR_VALUE
            | gl::LINE_WIDTH
            | gl::POLYGON_OFFSET_FACTOR
            | gl::POLYGON_OFFSET_UNITS
            | gl::SAMPLE_COVERAGE_VALUE => 1,
            _ => return None,
        };
        let mut values = [0.0f32; 4];
        unsafe {
            gl::GetFloatv(pname, values.as_mut_ptr());
        }
        Some(self.driver_result().map(|()| {
            if count == 1 {
                super::float_values::encode(values[0])
            } else {
                values[..count]
                    .iter()
                    .copied()
                    .map(super::float_values::encode)
                    .collect()
            }
        }))
    }

    fn integer_parameter(&mut self, pname: u32) -> Result<Value> {
        let count = match pname {
            gl::VIEWPORT | gl::SCISSOR_BOX | gl::COLOR_WRITEMASK => 4,
            gl::MAX_VIEWPORT_DIMS => 2,
            gl::SAMPLE_COVERAGE_INVERT | gl::GENERATE_MIPMAP_HINT => 1,
            _ if INTEGERS.contains(&pname) => 1,
            _ => return Err(gl::INVALID_ENUM),
        };
        let mut values = [0i32; 4];
        unsafe {
            gl::GetIntegerv(pname, values.as_mut_ptr());
        }
        self.driver_result()?;
        Ok(match pname {
            gl::COLOR_WRITEMASK => json!(values.map(|n| n != 0)),
            gl::DEPTH_WRITEMASK | gl::SAMPLE_COVERAGE_INVERT => json!(values[0] != 0),
            gl::STENCIL_VALUE_MASK
            | gl::STENCIL_WRITEMASK
            | gl::STENCIL_BACK_VALUE_MASK
            | gl::STENCIL_BACK_WRITEMASK => json!(values[0] as u32),
            _ if count == 1 => json!(values[0]),
            _ => json!(&values[..count]),
        })
    }
}
