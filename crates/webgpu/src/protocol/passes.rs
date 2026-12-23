use super::Id;
use serde::Deserialize;
use wgpu_types as wgt;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Load {
    Load,
    Clear,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Store {
    Store,
    Discard,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ColorAttachment {
    /// A view, or a texture whose default view is attached.
    pub view: Id,
    #[serde(default)]
    pub depth_slice: Option<u32>,
    #[serde(default)]
    pub resolve_target: Option<Id>,
    #[serde(default)]
    pub clear_value: [f64; 4],
    pub load_op: Load,
    pub store_op: Store,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DepthStencilAttachment {
    pub view: Id,
    #[serde(default)]
    pub depth_clear_value: Option<f32>,
    #[serde(default)]
    pub depth_load_op: Option<Load>,
    #[serde(default)]
    pub depth_store_op: Option<Store>,
    #[serde(default)]
    pub depth_read_only: bool,
    #[serde(default)]
    pub stencil_clear_value: u32,
    #[serde(default)]
    pub stencil_load_op: Option<Load>,
    #[serde(default)]
    pub stencil_store_op: Option<Store>,
    #[serde(default)]
    pub stencil_read_only: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TimestampWrites {
    pub query_set: Id,
    #[serde(default)]
    pub beginning_of_pass_write_index: Option<u32>,
    #[serde(default)]
    pub end_of_pass_write_index: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RenderPass {
    #[serde(default)]
    pub label: String,
    pub color_attachments: Vec<Option<ColorAttachment>>,
    #[serde(default)]
    pub depth_stencil_attachment: Option<DepthStencilAttachment>,
    #[serde(default)]
    pub occlusion_query_set: Option<Id>,
    #[serde(default = "RenderPass::default_max_draw_count")]
    pub max_draw_count: u64,
    #[serde(default)]
    pub timestamp_writes: Option<TimestampWrites>,
}

impl RenderPass {
    fn default_max_draw_count() -> u64 {
        50_000_000
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ComputePass {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub timestamp_writes: Option<TimestampWrites>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BundleLayout {
    #[serde(default)]
    pub label: String,
    pub color_formats: Vec<Option<wgt::TextureFormat>>,
    #[serde(default)]
    pub depth_stencil_format: Option<wgt::TextureFormat>,
    pub sample_count: u32,
    #[serde(default)]
    pub depth_read_only: bool,
    #[serde(default)]
    pub stencil_read_only: bool,
}
