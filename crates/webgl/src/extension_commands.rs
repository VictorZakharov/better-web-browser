//! Closed browser extension negotiation; native availability never implies author enablement.
use super::compressed_capabilities::Family;
use super::extensions::Extensions;
use super::texture_capabilities::TextureCapability;
use super::{ApiVersion, Command, Result, WebGl, gl, json};
use serde_json::Value;
use std::ffi::CStr;

// WebGL2 incorporates these contracts as core, rather than returning a
// WebGL1 extension object. See the WebGL2 specification's extension changes.
const PROMOTED: [&str; 7] = [
    "WEBGL_draw_buffers",
    "ANGLE_instanced_arrays",
    "OES_vertex_array_object",
    "OES_element_index_uint",
    "OES_standard_derivatives",
    "EXT_frag_depth",
    "EXT_shader_texture_lod",
];
/// Extensions of WebGL2 only.
const CORE_ONLY: [&str; 2] = ["OES_draw_buffers_indexed", "EXT_color_buffer_float"];

/// An extension that is one native request: its name, availability and admission flag.
type Switch = (&'static CStr, bool, fn(&mut Extensions) -> &mut bool);

impl WebGl {
    pub(super) fn extension_command(&mut self, c: &Command) -> Result<Value> {
        match c.op.as_str() {
            "supportedExtensions" => Ok(json!(self.supported_extensions())),
            "enableExtension" => self.enable_extension(&c.text).map(|enabled| json!(enabled)),
            _ => Err(gl::INVALID_OPERATION),
        }
    }

    fn supported_extensions(&self) -> Vec<&'static str> {
        let core = self.options.api == ApiVersion::Two;
        let extensions = &self.extensions;
        let mut names = Vec::new();
        let mut offer = |available: bool, name: &'static str| {
            if available && !(core && PROMOTED.contains(&name)) {
                names.push(name);
            }
        };
        offer(
            core && extensions.available_indexed_blend,
            "OES_draw_buffers_indexed",
        );
        offer(extensions.available_multi_draw, "WEBGL_multi_draw");
        offer(
            extensions.available_parallel_compile,
            "KHR_parallel_shader_compile",
        );
        for family in Family::ALL {
            offer(
                extensions.compressed.available(family),
                family.public_name(),
            );
        }
        offer(
            core && extensions.available_core_color_float,
            "EXT_color_buffer_float",
        );
        offer(extensions.available_draw_buffers, "WEBGL_draw_buffers");
        offer(extensions.available_instancing, "ANGLE_instanced_arrays");
        offer(
            extensions.available_vertex_arrays,
            "OES_vertex_array_object",
        );
        offer(extensions.available_uint_indices, "OES_element_index_uint");
        offer(extensions.available_derivatives, "OES_standard_derivatives");
        offer(extensions.available_frag_depth, "EXT_frag_depth");
        offer(extensions.available_texture_lod, "EXT_shader_texture_lod");
        for capability in TextureCapability::ALL {
            offer(
                capability.exposed_in(self.options.api)
                    && extensions.textures.available(capability),
                capability.public_name(),
            );
        }
        names
    }

    fn enable_extension(&mut self, name: &str) -> Result<bool> {
        let core = self.options.api == ApiVersion::Two;
        if core && PROMOTED.contains(&name) || !core && CORE_ONLY.contains(&name) {
            return Ok(false);
        }
        let texture = TextureCapability::ALL
            .into_iter()
            .find(|capability| capability.public_name() == name);
        let enabled = if let Some(capability) = texture {
            if !capability.exposed_in(self.options.api) {
                return Ok(false);
            }
            self.enable_texture_capability(capability)
        } else if name == "OES_vertex_array_object" {
            self.enable_vertex_arrays()?
        } else {
            self.extensions.enable_by_name(name)
        };
        self.driver_result()?;
        Ok(enabled)
    }

    fn enable_texture_capability(&mut self, capability: TextureCapability) -> bool {
        if self.options.api != ApiVersion::Two || capability != TextureCapability::ColorHalfFloat {
            return self.extensions.enable_texture(capability);
        }
        // Half texture uploads are core in WebGL2. The optional
        // color extension must not request a WebGL1 OES dependency.
        let enabled = self.extensions.enable_simple(
            capability.native_name(),
            self.extensions.textures.available(capability),
        );
        self.extensions.textures.confirm(capability, enabled);
        enabled
    }
}

impl Extensions {
    fn enable_by_name(&mut self, name: &str) -> bool {
        let family = Family::ALL
            .into_iter()
            .find(|family| family.public_name() == name);
        if let Some(family) = family {
            return self.enable_compressed(family);
        }
        match name {
            "ANGLE_instanced_arrays" => self.enable_instancing(),
            "WEBGL_multi_draw" => {
                // WebGL's extension implicitly admits instancing;
                // WebGL2's instanced commands remain core methods.
                self.multi_draw = self.enable_instancing()
                    && self.enable_simple(c"GL_ANGLE_multi_draw", self.available_multi_draw);
                self.multi_draw
            }
            "EXT_color_buffer_float" => {
                self.core_color_float = self.enable_simple(
                    c"GL_EXT_color_buffer_float",
                    self.available_core_color_float,
                ) && self.enable_implicit_float_blend();
                self.core_color_float
            }
            _ => self.enable_switch(name),
        }
    }

    fn enable_switch(&mut self, name: &str) -> bool {
        let Some((native, available, flag)) = self.switch(name) else {
            return false;
        };
        let enabled = self.enable_simple(native, available);
        *flag(self) = enabled;
        enabled
    }

    fn switch(&self, name: &str) -> Option<Switch> {
        Some(match name {
            "OES_draw_buffers_indexed" => (
                c"GL_OES_draw_buffers_indexed",
                self.available_indexed_blend,
                |extensions| &mut extensions.indexed_blend,
            ),
            "KHR_parallel_shader_compile" => (
                c"GL_KHR_parallel_shader_compile",
                self.available_parallel_compile,
                |extensions| &mut extensions.parallel_compile,
            ),
            "WEBGL_draw_buffers" => (
                c"GL_EXT_draw_buffers",
                self.available_draw_buffers,
                |extensions| &mut extensions.draw_buffers,
            ),
            "OES_element_index_uint" => (
                c"GL_OES_element_index_uint",
                self.available_uint_indices,
                |extensions| &mut extensions.uint_indices,
            ),
            "OES_standard_derivatives" => (
                c"GL_OES_standard_derivatives",
                self.available_derivatives,
                |extensions| &mut extensions.derivatives,
            ),
            "EXT_frag_depth" => (
                c"GL_EXT_frag_depth",
                self.available_frag_depth,
                |extensions| &mut extensions.frag_depth,
            ),
            "EXT_shader_texture_lod" => (
                c"GL_EXT_shader_texture_lod",
                self.available_texture_lod,
                |extensions| &mut extensions.texture_lod,
            ),
            _ => return None,
        })
    }
}
