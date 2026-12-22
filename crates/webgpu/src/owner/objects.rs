//! Typed lookup of the native objects named by JavaScript identities.
use super::device::Device;
use crate::protocol::Id;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use wgpu_core::binding_model::{BindGroup, BindGroupLayout, PipelineLayout};
use wgpu_core::command::{CommandBuffer, RenderBundle};
use wgpu_core::instance::Adapter;
use wgpu_core::pipeline::{ComputePipeline, RenderPipeline, ShaderModule};
use wgpu_core::resource::{Buffer, ExternalTexture, QuerySet, Sampler, Texture, TextureView};
use wgpu_types::{TextureFormat, TextureUsages};

pub(crate) enum Object {
    Adapter(Arc<Adapter>),
    Device(Rc<Device>),
    Buffer(Arc<Buffer>),
    Texture(Arc<Texture>, TextureInfo),
    View(Arc<TextureView>),
    Sampler(Arc<Sampler>),
    /// The plane texture lives exactly as long as the imported handle.
    ExternalTexture(Arc<ExternalTexture>, Arc<Texture>),
    QuerySet(Arc<QuerySet>),
    BindGroupLayout(Arc<BindGroupLayout>),
    PipelineLayout(Arc<PipelineLayout>),
    BindGroup(Arc<BindGroup>),
    ShaderModule(Arc<ShaderModule>, String),
    ComputePipeline(Arc<ComputePipeline>),
    RenderPipeline(Arc<RenderPipeline>),
    CommandBuffer(Arc<CommandBuffer>),
    Bundle(Arc<RenderBundle>, BundleInfo),
}

/// What a pass must know about a bundle before executing it.
#[derive(Clone, Default)]
pub(crate) struct BundleInfo {
    /// Draws that count towards the pass's `maxDrawCount`.
    pub(crate) draws: u64,
    /// A recorded pipeline that reads the pass's stencil reference.
    pub(crate) stencil: Option<Arc<RenderPipeline>>,
}

/// Creation facts wgpu-core keeps private but image copies must validate.
#[derive(Clone, Copy)]
pub(crate) struct TextureInfo {
    pub(crate) device: Id,
    pub(crate) format: TextureFormat,
    pub(crate) usage: TextureUsages,
    pub(crate) destroyed: bool,
}

#[derive(Default)]
pub(crate) struct Objects {
    table: HashMap<Id, Object>,
    /// Render pipelines whose stencil test or operations read the reference.
    stencil: HashSet<Id>,
}

macro_rules! lookups {
    ($($name:ident: $variant:ident -> $type:ty;)*) => {
        $(pub(crate) fn $name(&self, id: Id) -> Result<$type, String> {
            match self.table.get(&id) {
                Some(Object::$variant(object, ..)) => Ok(object.clone()),
                _ => Err(format!(concat!("WebGPU object {} is not a ", stringify!($variant)), id)),
            }
        })*
    };
}

impl Objects {
    lookups! {
        adapter: Adapter -> Arc<Adapter>;
        device: Device -> Rc<Device>;
        buffer: Buffer -> Arc<Buffer>;
        texture: Texture -> Arc<Texture>;
        query_set: QuerySet -> Arc<QuerySet>;
        bind_group_layout: BindGroupLayout -> Arc<BindGroupLayout>;
        pipeline_layout: PipelineLayout -> Arc<PipelineLayout>;
        bind_group: BindGroup -> Arc<BindGroup>;
        shader_module: ShaderModule -> Arc<ShaderModule>;
        compute_pipeline: ComputePipeline -> Arc<ComputePipeline>;
        render_pipeline: RenderPipeline -> Arc<RenderPipeline>;
        command_buffer: CommandBuffer -> Arc<CommandBuffer>;
        bundle: Bundle -> Arc<RenderBundle>;
    }

    pub(crate) fn mark_destroyed(&mut self, id: Id) {
        if let Some(Object::Texture(_, info)) = self.table.get_mut(&id) {
            info.destroyed = true;
        }
    }

    pub(crate) fn get(&self, id: Id) -> Option<&Object> {
        self.table.get(&id)
    }

    /// A view, or the default view of a texture named where a view is expected.
    pub(crate) fn view(&self, id: Id) -> Result<Arc<TextureView>, String> {
        match self.table.get(&id) {
            Some(Object::View(view)) => Ok(view.clone()),
            Some(Object::Texture(texture, _)) => Ok(texture.create_view(&Default::default())),
            _ => Err(format!("WebGPU object {id} is not a texture or view")),
        }
    }

    pub(crate) fn bundle_info(&self, id: Id) -> BundleInfo {
        match self.table.get(&id) {
            Some(Object::Bundle(_, info)) => info.clone(),
            _ => BundleInfo::default(),
        }
    }

    pub(crate) fn note_stencil_reference(&mut self, pipeline: Id) {
        self.stencil.insert(pipeline);
    }

    pub(crate) fn reads_stencil_reference(&self, pipeline: Id) -> bool {
        self.stencil.contains(&pipeline)
    }

    pub(crate) fn texture_info(&self, id: Id) -> Result<TextureInfo, String> {
        match self.table.get(&id) {
            Some(Object::Texture(_, info)) => Ok(*info),
            _ => Err(format!("WebGPU object {id} is not a texture")),
        }
    }

    pub(crate) fn insert(&mut self, id: Id, object: Object) {
        self.table.insert(id, object);
    }

    pub(crate) fn remove(&mut self, id: Id) -> Option<Object> {
        self.stencil.remove(&id);
        self.table.remove(&id)
    }

    pub(crate) fn devices(&self) -> Vec<Rc<Device>> {
        self.table
            .values()
            .filter_map(|object| match object {
                Object::Device(device) => Some(device.clone()),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn clear(&mut self) {
        // Children keep their device alive; drop them before the devices.
        self.table
            .retain(|_, object| matches!(object, Object::Device(_)));
        self.table.clear();
    }
}
