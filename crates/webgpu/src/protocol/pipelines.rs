use super::Id;
use serde::Deserialize;
use wgpu_types as wgt;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Stage {
    pub module: Id,
    #[serde(default)]
    pub entry_point: Option<String>,
    /// JSON has no non-finite numbers, and Web IDL's `double` excludes them.
    #[serde(default)]
    pub constants: Vec<(String, f64)>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Compute {
    pub device: Id,
    pub id: Id,
    #[serde(default)]
    pub label: String,
    /// `None` is `"auto"`.
    #[serde(default)]
    pub layout: Option<Id>,
    pub compute: Stage,
    /// Present for `createComputePipelineAsync`.
    #[serde(default)]
    pub request: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Render {
    pub device: Id,
    pub id: Id,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub layout: Option<Id>,
    pub vertex: Vertex,
    pub primitive: Primitive,
    #[serde(default)]
    pub depth_stencil: Option<DepthStencil>,
    pub multisample: Multisample,
    #[serde(default)]
    pub fragment: Option<Fragment>,
    #[serde(default)]
    pub request: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Vertex {
    pub stage: Stage,
    #[serde(default)]
    pub buffers: Vec<Option<VertexBuffer>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VertexBuffer {
    pub array_stride: u64,
    pub step_mode: wgt::VertexStepMode,
    pub attributes: Vec<wgt::VertexAttribute>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum CullMode {
    None,
    Front,
    Back,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Primitive {
    pub topology: wgt::PrimitiveTopology,
    #[serde(default)]
    pub strip_index_format: Option<wgt::IndexFormat>,
    pub front_face: wgt::FrontFace,
    pub cull_mode: CullMode,
    #[serde(default)]
    pub unclipped_depth: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DepthStencil {
    pub format: wgt::TextureFormat,
    #[serde(default)]
    pub depth_write_enabled: Option<bool>,
    #[serde(default)]
    pub depth_compare: Option<wgt::CompareFunction>,
    pub stencil_front: wgt::StencilFaceState,
    pub stencil_back: wgt::StencilFaceState,
    pub stencil_read_mask: u32,
    pub stencil_write_mask: u32,
    pub depth_bias: i32,
    pub depth_bias_slope_scale: f32,
    pub depth_bias_clamp: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Multisample {
    pub count: u32,
    pub mask: u32,
    #[serde(default)]
    pub alpha_to_coverage_enabled: bool,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Fragment {
    pub stage: Stage,
    pub targets: Vec<Option<ColorTarget>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ColorTarget {
    pub format: wgt::TextureFormat,
    #[serde(default)]
    pub blend: Option<wgt::BlendState>,
    pub write_mask: u32,
}
