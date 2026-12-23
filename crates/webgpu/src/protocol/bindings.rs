use super::Id;
use serde::Deserialize;
use wgpu_types as wgt;

#[derive(Debug, Deserialize)]
pub(crate) struct BindGroupLayout {
    pub device: Id,
    pub id: Id,
    #[serde(default)]
    pub label: String,
    pub entries: Vec<LayoutEntry>,
}

/// WebGPU requires exactly one resource member. The owner checks the count, so
/// the error enters the device's error scopes instead of throwing.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LayoutEntry {
    pub binding: u32,
    pub visibility: u32,
    #[serde(default)]
    pub buffer: Option<BufferLayout>,
    #[serde(default)]
    pub sampler: Option<SamplerLayout>,
    #[serde(default)]
    pub texture: Option<TextureLayout>,
    #[serde(default)]
    pub storage_texture: Option<StorageTextureLayout>,
    #[serde(default)]
    pub external_texture: Option<ExternalTextureLayout>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum BufferType {
    Uniform,
    Storage,
    ReadOnlyStorage,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BufferLayout {
    #[serde(rename = "type")]
    pub kind: BufferType,
    #[serde(default)]
    pub has_dynamic_offset: bool,
    #[serde(default)]
    pub min_binding_size: u64,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum SamplerType {
    Filtering,
    NonFiltering,
    Comparison,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SamplerLayout {
    #[serde(rename = "type")]
    pub kind: SamplerType,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum SampleType {
    Float,
    UnfilterableFloat,
    Depth,
    Sint,
    Uint,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TextureLayout {
    pub sample_type: SampleType,
    pub view_dimension: wgt::TextureViewDimension,
    #[serde(default)]
    pub multisampled: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StorageTextureLayout {
    pub access: wgt::StorageTextureAccess,
    pub format: wgt::TextureFormat,
    pub view_dimension: wgt::TextureViewDimension,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ExternalTextureLayout {}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PipelineLayout {
    pub device: Id,
    pub id: Id,
    #[serde(default)]
    pub label: String,
    pub bind_group_layouts: Vec<Option<Id>>,
    #[serde(default)]
    pub immediate_size: u32,
}

#[derive(Debug, Deserialize)]
pub(crate) struct BindGroup {
    pub device: Id,
    pub id: Id,
    #[serde(default)]
    pub label: String,
    pub layout: Id,
    pub entries: Vec<GroupEntry>,
}

/// `resource` may name a buffer, sampler, texture, view or external texture;
/// textures and buffers bind their default view and range.
#[derive(Debug, Deserialize)]
pub(crate) struct GroupEntry {
    pub binding: u32,
    pub resource: Id,
    #[serde(default)]
    pub offset: u64,
    #[serde(default)]
    pub size: Option<u64>,
}
