//! Whitelisted extension entry points from the existing ANGLE backend.
//! Signatures follow ANGLE's pinned GLES2/gl2ext.h and gl2ext_angle.h. No author
//! supplied name, native pointer or extension outside our implemented set is loaded.
use super::gl;
use super::texture_capabilities::TextureCapabilities;
use mozangle::egl::ffi as egl;
use std::ffi::{CStr, c_void};

pub(super) type DrawArrays = unsafe extern "system" fn(u32, i32, i32, i32);
pub(super) type DrawElements = unsafe extern "system" fn(u32, i32, u32, *const c_void, i32);
pub(super) type Divisor = unsafe extern "system" fn(u32, u32);
type RequestExtension = unsafe extern "system" fn(*const i8);
pub(super) type GenArrays = unsafe extern "system" fn(i32, *mut u32);
pub(super) type DeleteArrays = unsafe extern "system" fn(i32, *const u32);
pub(super) type BindArray = unsafe extern "system" fn(u32);
pub(super) type IsArray = unsafe extern "system" fn(u32) -> u8;
pub(super) type DrawBuffers = unsafe extern "system" fn(i32, *const u32);

pub(super) struct Extensions {
    pub indexed_blend_entries: Option<super::indexed_blend_entries::Entries>,
    pub available_indexed_blend: bool,
    pub indexed_blend: bool,
    pub multi_draw_entries: Option<super::multi_draw_entries::Entries>,
    pub available_multi_draw: bool,
    pub multi_draw: bool,
    pub available_parallel_compile: bool,
    pub parallel_compile: bool,
    pub available_core_color_float: bool,
    pub core_color_float: bool,
    pub textures: TextureCapabilities,
    pub compressed: super::compressed_capabilities::Capabilities,
    pub arrays: Option<DrawArrays>,
    pub elements: Option<DrawElements>,
    pub divisor: Option<Divisor>,
    request: Option<RequestExtension>,
    pub available_instancing: bool,
    pub instancing: bool,
    pub gen_arrays: Option<GenArrays>,
    pub bind_array: Option<BindArray>,
    pub is_array: Option<IsArray>,
    pub available_vertex_arrays: bool,
    pub vertex_arrays: bool,
    pub available_uint_indices: bool,
    pub available_derivatives: bool,
    pub uint_indices: bool,
    pub derivatives: bool,
    pub available_frag_depth: bool,
    pub available_texture_lod: bool,
    pub frag_depth: bool,
    pub texture_lod: bool,
    pub available_draw_buffers: bool,
    pub draw_buffers: bool,
    pub draw_buffers_entry: Option<DrawBuffers>,
    pub max_draw_buffers: u32,
    pub max_color_attachments: u32,
}

macro_rules! entry {
    ($name:literal, $kind:ty) => {{
        // SAFETY: a fixed ANGLE symbol with the exact pinned Khronos ABI. EGL
        // resolves only our linked backend; absence disables the whole extension.
        let pointer = unsafe { egl::GetProcAddress($name.as_ptr()) };
        if pointer.is_null() {
            None
        } else {
            Some(unsafe {
                std::mem::transmute::<egl::types::__eglMustCastToProperFunctionPointerType, $kind>(
                    pointer,
                )
            })
        }
    }};
}

/// What the driver has enabled, and what it would enable on request.
struct Advertised {
    enabled: Vec<String>,
    requestable: Vec<String>,
    request: Option<RequestExtension>,
}

impl Advertised {
    fn read() -> Self {
        let enabled = extension_string(gl::EXTENSIONS);
        let request = if enabled.contains(&"GL_ANGLE_request_extension".into()) {
            entry!(c"glRequestExtensionANGLE", RequestExtension)
        } else {
            None
        };
        let requestable = if request.is_some() {
            extension_string(0x93a8)
        } else {
            Vec::new()
        };
        Self {
            enabled,
            requestable,
            request,
        }
    }

    fn names(&self) -> impl Iterator<Item = &str> {
        self.enabled
            .iter()
            .chain(&self.requestable)
            .map(String::as_str)
    }

    fn has(&self, name: &str) -> bool {
        self.names().any(|value| value == name)
    }
}

struct DrawBufferSupport {
    available: bool,
    entry: Option<DrawBuffers>,
    max_draw_buffers: i32,
    max_color_attachments: i32,
}

impl DrawBufferSupport {
    fn load(advertised: &Advertised) -> Self {
        let entry = entry!(c"glDrawBuffersEXT", DrawBuffers);
        let mut max_draw_buffers = 0;
        let mut max_color_attachments = 0;
        // Private draw-buffers admission supplies scalar capability queries;
        // public queries still require explicit author extension admission.
        unsafe {
            gl::GetIntegerv(0x8824, &mut max_draw_buffers);
            gl::GetIntegerv(0x8cdf, &mut max_color_attachments);
        }
        Self {
            available: advertised.has("GL_EXT_draw_buffers")
                && entry.is_some()
                && max_draw_buffers >= 4
                && max_color_attachments >= max_draw_buffers,
            entry,
            max_draw_buffers,
            max_color_attachments,
        }
    }
}

/// The entry points of vertex arrays, which are of use together only.
fn vertex_array_entries() -> Option<(GenArrays, BindArray, IsArray)> {
    let generate = entry!(c"glGenVertexArraysOES", GenArrays)?;
    entry!(c"glDeleteVertexArraysOES", DeleteArrays)?;
    let bind = entry!(c"glBindVertexArrayOES", BindArray)?;
    let is_array = entry!(c"glIsVertexArrayOES", IsArray)?;
    Some((generate, bind, is_array))
}

impl Extensions {
    pub(super) fn new() -> Self {
        let advertised = Advertised::read();
        let arrays = entry!(c"glDrawArraysInstancedANGLE", DrawArrays);
        let elements = entry!(c"glDrawElementsInstancedANGLE", DrawElements);
        let divisor = entry!(c"glVertexAttribDivisorANGLE", Divisor);
        let available_instancing = advertised.has("GL_ANGLE_instanced_arrays")
            && arrays.is_some()
            && elements.is_some()
            && divisor.is_some();
        let vertex_arrays = vertex_array_entries();
        let draw_buffers = DrawBufferSupport::load(&advertised);
        let multi_draw_entries = super::multi_draw_entries::Entries::load();
        let indexed_blend_entries = super::indexed_blend_entries::Entries::load();
        Self {
            indexed_blend_entries,
            available_indexed_blend: indexed_blend_entries.is_some()
                && advertised.has("GL_OES_draw_buffers_indexed"),
            indexed_blend: false,
            multi_draw_entries,
            available_multi_draw: available_instancing
                && multi_draw_entries.is_some()
                && advertised.has("GL_ANGLE_multi_draw"),
            multi_draw: false,
            available_parallel_compile: advertised.has("GL_KHR_parallel_shader_compile"),
            parallel_compile: false,
            available_core_color_float: advertised.has("GL_EXT_color_buffer_float"),
            core_color_float: false,
            textures: TextureCapabilities::discover(advertised.names()),
            compressed: super::compressed_capabilities::Capabilities::discover(advertised.names()),
            available_instancing,
            arrays,
            elements,
            divisor,
            request: advertised.request,
            instancing: false,
            available_vertex_arrays: vertex_arrays.is_some()
                && advertised.has("GL_OES_vertex_array_object"),
            gen_arrays: vertex_arrays.map(|entries| entries.0),
            bind_array: vertex_arrays.map(|entries| entries.1),
            is_array: vertex_arrays.map(|entries| entries.2),
            vertex_arrays: false,
            available_uint_indices: advertised.has("GL_OES_element_index_uint"),
            available_derivatives: advertised.has("GL_OES_standard_derivatives"),
            uint_indices: false,
            derivatives: false,
            available_frag_depth: advertised.has("GL_EXT_frag_depth"),
            available_texture_lod: advertised.has("GL_EXT_shader_texture_lod"),
            frag_depth: false,
            texture_lod: false,
            available_draw_buffers: draw_buffers.available,
            draw_buffers: false,
            draw_buffers_entry: draw_buffers.entry,
            max_draw_buffers: draw_buffers.max_draw_buffers.clamp(0, 16) as u32,
            max_color_attachments: draw_buffers.max_color_attachments.clamp(0, 16) as u32,
        }
    }
    pub(super) fn enable_vertex_arrays(&mut self) -> bool {
        if self.vertex_arrays {
            return true;
        }
        if !self.available_vertex_arrays {
            return false;
        }
        self.vertex_arrays = self.request_named(c"GL_OES_vertex_array_object");
        self.vertex_arrays
    }
    pub(super) fn enable_instancing(&mut self) -> bool {
        if self.instancing {
            return true;
        }
        if !self.available_instancing {
            return false;
        }
        self.instancing = self.request_named(c"GL_ANGLE_instanced_arrays");
        self.instancing
    }
    pub(super) fn enable_simple(&mut self, name: &CStr, available: bool) -> bool {
        if !available {
            return false;
        }
        // Some baseline extensions (notably ANGLE_depth_texture) are already
        // enabled and not requestable. Re-requesting them generates an error.
        is_enabled(name) || self.request_named(name)
    }

    fn request_named(&self, name: &CStr) -> bool {
        if let Some(request) = self.request {
            unsafe {
                request(name.as_ptr());
            }
        }
        is_enabled(name)
    }
}

fn contains(names: &[String], name: &CStr) -> bool {
    names
        .iter()
        .any(|value| value.as_bytes() == name.to_bytes())
}

fn is_enabled(name: &CStr) -> bool {
    contains(&extension_string(gl::EXTENSIONS), name)
}

fn extension_string(pname: u32) -> Vec<String> {
    // Trusted driver-owned, NUL-terminated string, never an author pointer.
    let pointer = unsafe { gl::GetString(pname) };
    if pointer.is_null() {
        return Vec::new();
    }
    let text = unsafe { CStr::from_ptr(pointer.cast()) }.to_bytes();
    if text.len() > 32 * 1024 {
        return Vec::new();
    }
    std::str::from_utf8(text)
        .unwrap_or("")
        .split_ascii_whitespace()
        .map(str::to_owned)
        .collect()
}

pub(super) fn initialize_storage() -> std::result::Result<(), String> {
    // These private native format dependencies do not expose any author API.
    // Request fixed private format dependencies before surface allocation.
    // Native availability never grants the corresponding author extension.
    let enabled = extension_string(gl::EXTENSIONS);
    let request = entry!(c"glRequestExtensionANGLE", RequestExtension)
        .ok_or_else(|| "ANGLE extension request entry point unavailable".to_owned())?;
    let available = extension_string(0x93a8);
    for name in [
        c"GL_OES_rgb8_rgba8",
        c"GL_EXT_texture_storage",
        c"GL_OES_depth24",
        c"GL_EXT_draw_buffers",
    ] {
        if contains(&enabled, name) {
            continue;
        }
        if !contains(&available, name) {
            return Err(format!(
                "ANGLE native storage capability unavailable: {}",
                name.to_string_lossy()
            ));
        }
        unsafe {
            request(name.as_ptr());
        }
        if unsafe { gl::GetError() } != gl::NO_ERROR || !is_enabled(name) {
            return Err(format!(
                "ANGLE native storage capability request failed: {}",
                name.to_string_lossy()
            ));
        }
    }
    Ok(())
}
pub(super) unsafe fn delete_vertex_array(name: u32, api: super::ApiVersion) {
    let entry = match api {
        super::ApiVersion::One => entry!(c"glDeleteVertexArraysOES", DeleteArrays),
        super::ApiVersion::Two => entry!(c"glDeleteVertexArrays", DeleteArrays),
    };
    if let Some(delete) = entry {
        unsafe {
            delete(1, &name);
        }
    }
}
pub(super) unsafe fn delete_sampler(name: u32) {
    if let Some(delete) = entry!(c"glDeleteSamplers", DeleteArrays) {
        unsafe { delete(1, &name) };
    }
}

#[cfg(test)]
mod texture_tests {
    use super::super::texture_capabilities::TextureCapability;
    use super::*;

    #[test]
    fn pinned_warp_supports_the_texture_render_target_foundations() {
        super::super::session::run_native_test(|| {
            let _context = super::super::context::NativeContext::new().unwrap();
            let mut extensions = Extensions::new();
            let mut names = extension_string(gl::EXTENSIONS);
            names.extend(extension_string(0x93a8));
            for capability in TextureCapability::ALL {
                assert!(!extensions.textures.enabled(capability));
            }
            for capability in TextureCapability::ALL {
                // This context is GLES2/WebGL1. WebGL2-only capabilities have
                // their own real GLES3 allocation/readback tests.
                if !capability.exposed_in(super::super::ApiVersion::One) {
                    continue;
                }
                assert!(
                    extensions.textures.available(capability),
                    "missing {capability:?}; native capabilities: {names:?}"
                );
                assert!(
                    extensions.enable_texture(capability),
                    "request failed {capability:?}"
                );
                assert!(extensions.textures.enabled(capability));
                assert_eq!(unsafe { gl::GetError() }, gl::NO_ERROR, "{capability:?}");
            }
        });
    }
}
