use super::Id;
use serde::Deserialize;
use wgpu_types as wgt;

fn one() -> u32 {
    1
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Texture {
    pub device: Id,
    pub id: Id,
    #[serde(default)]
    pub label: String,
    pub size: [u32; 3],
    #[serde(default = "one")]
    pub mip_level_count: u32,
    #[serde(default = "one")]
    pub sample_count: u32,
    pub dimension: wgt::TextureDimension,
    pub format: wgt::TextureFormat,
    pub usage: u32,
    #[serde(default)]
    pub view_formats: Vec<wgt::TextureFormat>,
    #[serde(default)]
    pub texture_binding_view_dimension: Option<wgt::TextureViewDimension>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct View {
    pub texture: Id,
    pub id: Id,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub format: Option<wgt::TextureFormat>,
    #[serde(default)]
    pub dimension: Option<wgt::TextureViewDimension>,
    #[serde(default)]
    pub usage: u32,
    pub aspect: wgt::TextureAspect,
    #[serde(default)]
    pub base_mip_level: u32,
    #[serde(default)]
    pub mip_level_count: Option<u32>,
    #[serde(default)]
    pub base_array_layer: u32,
    #[serde(default)]
    pub array_layer_count: Option<u32>,
    #[serde(default)]
    pub swizzle: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Sampler {
    pub device: Id,
    pub id: Id,
    #[serde(default)]
    pub label: String,
    pub address_mode_u: wgt::AddressMode,
    pub address_mode_v: wgt::AddressMode,
    pub address_mode_w: wgt::AddressMode,
    pub mag_filter: wgt::FilterMode,
    pub min_filter: wgt::FilterMode,
    pub mipmap_filter: wgt::MipmapFilterMode,
    pub lod_min_clamp: f32,
    pub lod_max_clamp: f32,
    #[serde(default)]
    pub compare: Option<wgt::CompareFunction>,
    pub max_anisotropy: u16,
}

/// Bytes: tightly packed straight-alpha RGBA8 pixels of the current frame.
#[derive(Debug, Deserialize)]
pub(crate) struct ExternalTexture {
    pub device: Id,
    pub id: Id,
    #[serde(default)]
    pub label: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CopyTexture {
    pub texture: Id,
    #[serde(default)]
    pub mip_level: u32,
    #[serde(default)]
    pub origin: [u32; 3],
    pub aspect: wgt::TextureAspect,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BufferLayout {
    #[serde(default)]
    pub offset: u64,
    #[serde(default)]
    pub bytes_per_row: Option<u32>,
    #[serde(default)]
    pub rows_per_image: Option<u32>,
}

/// Bytes: tightly packed straight-alpha RGBA8 pixels of the whole source.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExternalImage {
    pub device: Id,
    pub source_width: u32,
    pub source_height: u32,
    #[serde(default)]
    pub source_origin: [u32; 2],
    #[serde(default)]
    pub flip_y: bool,
    pub destination: CopyTexture,
    #[serde(default)]
    pub premultiplied_alpha: bool,
    #[serde(default)]
    pub display_p3: bool,
    pub size: [u32; 3],
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Canvas {
    pub canvas: Id,
    pub device: Id,
    pub width: u32,
    pub height: u32,
    pub format: wgt::TextureFormat,
    pub usage: u32,
    #[serde(default)]
    pub view_formats: Vec<wgt::TextureFormat>,
    #[serde(default)]
    pub opaque: bool,
    #[serde(default)]
    pub display_p3: bool,
}
