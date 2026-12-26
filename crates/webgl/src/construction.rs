//! Provider version and private surface admission belong to context construction.
use super::*;

impl WebGl {
    pub(super) fn new(
        width: u32,
        height: u32,
        options: Options,
    ) -> std::result::Result<Self, String> {
        // Unit tests retain the same real WARP provider on every machine.
        // Release browser/harness runs exercise production hardware selection.
        let software_only = crate::unit_test_backend::selected();
        let preferred = if software_only {
            None
        } else {
            adapter_selection::preferred(options.power_preference)
        };
        backend_policy::admit(options, software_only, preferred, |backend| {
            Self::new_with_backend(width, height, options, backend)
        })
    }

    pub(super) fn new_with_backend(
        width: u32,
        height: u32,
        options: Options,
        backend: backend_policy::Backend,
    ) -> std::result::Result<Self, String> {
        let native = NativeContext::for_backend(options.api, backend)?;
        let core = if options.api == ApiVersion::Two {
            Some(core_entries::CoreEntries::load()?)
        } else {
            None
        };
        let surface = Surface::new(width, height, options, core.as_ref())?;
        let surface_bytes = surface.bytes();
        unsafe {
            gl::ClearColor(0.0, 0.0, 0.0, 0.0);
        }
        let (attributes, units) = native_limits()?;
        // Keep the query, owned slots and shader built-ins on the same native
        // limit. Admission above bounds the arrays to 256 slots; clamping only
        // the JavaScript query would disagree with the native ESSL compiler.
        let mut context = Self {
            native,
            core,
            core_buffer_bindings: HashMap::new(),
            surface,
            gpu_frames: None,
            gpu_unavailable_extent: None,
            readback_cache: readback_cache::Cache::default(),
            shader_validation_cache: shader_validation_cache::Cache::default(),
            shader_validators: shader_validators::Validators::default(),
            pending_links: pending_links::PendingLinks::default(),
            compiler_events: compiler_events::Events::default(),
            uniform_reflection: uniform_reflection::Cache::default(),
            attribute_reflection: attribute_reflection::Cache::default(),
            index_cache: index_cache::Cache::default(),
            objects: Objects::new(options.api),
            default_draw_buffer: gl::BACK,
            errors: VecDeque::new(),
            options,
            stencil_masks: stencil_masks::StencilMasks::default(),
            resource_bytes: surface_bytes,
            resource_limit: resource_ceiling(),
            resource_diagnostics: Default::default(),
            execution_profile: Default::default(),
            array_buffer: 0,
            element_buffer: 0,
            program: 0,
            attributes: vec![buffers::Attribute::default(); attributes],
            attribute_values: vec![vertex_attributes::ValueKind::Float; attributes],
            extensions: extensions::Extensions::new(),
            vertex_arrays: vertex_arrays::VertexArrays::default(),
            framebuffer: 0,
            read_framebuffer: 0,
            default_read_buffer: gl::BACK,
            renderbuffer: 0,
            texture_unit: 0,
            textures: vec![[0; 4]; units],
            samplers: vec![0; units],
            indexed_uniforms: indexed_uniform_buffers::Bindings::new(options.api)?,
            query_objects: query_objects::State::default(),
            sync_objects: sync_objects::State::default(),
            transform_feedback: transform_feedback::State::new(options.api)?,
        };
        context.start_core()?;
        context.extensions.initialize_compiler()?;
        Ok(context)
    }

    /// WebGL2's features are not extensions: enable them once, here.
    fn start_core(&mut self) -> std::result::Result<(), String> {
        let Some(core) = &self.core else {
            return Ok(());
        };
        self.extensions.admit_core(core);
        self.enable_vertex_arrays()
            .map_err(|error| format!("Initialize GLES3 vertex state: GL {error:#x}"))?;
        // WebGL2 always enables fixed-index primitive restart, not an author capability.
        unsafe {
            gl::Enable(0x8d69);
        }
        self.driver_result()
            .map_err(|error| format!("Initialize WebGL2 core state: GL {error:#x}"))
    }
}
impl Drop for WebGl {
    fn drop(&mut self) {
        // gl::Compiler::onDestroy finalizes shared translator TLS when the last
        // native compiler is released. Destroy explicit validator handles first;
        // their destructors still require that TLS, even with no current EGL binding.
        // Each retained entry also initializes TLS itself: a peer's lazy native
        // compiler may already have retired without owning our validators.
        self.shader_validators.clear();
        self.gpu_frames = None;
        if self.native.make_current().is_ok() {
            if self.vertex_arrays.default_native != 0 {
                unsafe {
                    extensions::delete_vertex_array(
                        self.vertex_arrays.default_native,
                        self.options.api,
                    );
                }
            }
            self.objects.delete_all();
            if let Some(core) = &self.core {
                self.sync_objects.destroy(&core.sync);
            }
            self.surface.destroy();
        }
        self.native.destroy();
    }
}

/// The driver's vertex attributes and texture units.
fn native_limits() -> std::result::Result<(usize, usize), String> {
    let mut count = 0;
    let mut units = 0;
    // SAFETY: a current GLES2 context and writable scalar out-parameters.
    unsafe {
        gl::GetIntegerv(gl::MAX_VERTEX_ATTRIBS, &mut count);
        gl::GetIntegerv(gl::MAX_COMBINED_TEXTURE_IMAGE_UNITS, &mut units);
    }
    if !(8..=32).contains(&count) || !(8..=256).contains(&units) {
        return Err("ANGLE resource limits are outside the admitted WebGL baseline".into());
    }
    Ok((count as usize, units as usize))
}
