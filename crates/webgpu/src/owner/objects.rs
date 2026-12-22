//! Typed lookup of the native objects named by JavaScript identities.
use super::device::Device;
use crate::protocol::Id;
use std::collections::HashMap;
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
    Bundle(Arc<RenderBundle>),
}

/// Creation facts wgpu-core keeps private but image copies must validate.
#[derive(Clone, Copy)]
pub(crate) struct TextureInfo {
    pub(crate) device: Id,
    pub(crate) format: TextureFormat,
    pub(crate) usage: TextureUsages,
}

#[derive(Default)]
pub(crate) struct Objects(HashMap<Id, Object>);

macro_rules! lookups {
    ($($name:ident: $variant:ident -> $type:ty;)*) => {
        $(pub(crate) fn $name(&self, id: Id) -> Result<$type, String> {
            match self.0.get(&id) {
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

    pub(crate) fn get(&self, id: Id) -> Option<&Object> {
        self.0.get(&id)
    }

    /// A view, or the default view of a texture named where a view is expected.
    pub(crate) fn view(&self, id: Id) -> Result<Arc<TextureView>, String> {
        match self.0.get(&id) {
            Some(Object::View(view)) => Ok(view.clone()),
            Some(Object::Texture(texture, _)) => Ok(texture.create_view(&Default::default())),
            _ => Err(format!("WebGPU object {id} is not a texture or view")),
        }
    }

    pub(crate) fn texture_info(&self, id: Id) -> Result<TextureInfo, String> {
        match self.0.get(&id) {
            Some(Object::Texture(_, info)) => Ok(*info),
            _ => Err(format!("WebGPU object {id} is not a texture")),
        }
    }

    pub(crate) fn insert(&mut self, id: Id, object: Object) {
        self.0.insert(id, object);
    }

    pub(crate) fn remove(&mut self, id: Id) -> Option<Object> {
        self.0.remove(&id)
    }

    pub(crate) fn devices(&self) -> Vec<Rc<Device>> {
        self.0
            .values()
            .filter_map(|object| match object {
                Object::Device(device) => Some(device.clone()),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn clear(&mut self) {
        // Children keep their device alive; drop them before the devices.
        self.0.retain(|_, object| matches!(object, Object::Device(_)));
        self.0.clear();
    }
}
