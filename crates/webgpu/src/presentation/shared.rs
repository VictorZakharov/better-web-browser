//! Textures that carry a WebGPU frame from Direct3D 12 to Direct3D 11.
use super::interop::{Bridge, SharedTexture};
use crate::ledger;
use crate::owner::device::Device;
use std::sync::Arc;
use wgpu_core::resource::{Texture, TextureView};
use wgpu_types as wgt;

/// A texture that Direct3D 12 renders a frame into and Direct3D 11 copies it from.
pub(super) struct Shared {
    pub(super) native: SharedTexture,
    pub(super) texture: Arc<Texture>,
    pub(super) view: Arc<TextureView>,
    /// Number of the newest frame rendered into it.
    pub(super) frame: u64,
    /// Number of the last copy made from it.
    pub(super) busy: u64,
    _charge: Arc<()>,
}

impl Shared {
    pub(super) fn new(
        device: &Device,
        bridge: &Bridge,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        let native = bridge.texture(&device.raw_device, width, height)?;
        let size = wgt::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let format = wgt::TextureFormat::Bgra8Unorm;
        // SAFETY: the shared texture was just created on this device in
        // `COMMON` state, with these dimensions and render-target support.
        let (texture, error) = unsafe {
            let hal = wgpu_hal::dx12::Device::texture_from_raw(
                native.native12.clone(),
                format,
                wgt::TextureDimension::D2,
                size,
                1,
                1,
                None,
            );
            device.native.create_texture_from_hal(
                Box::new(hal),
                &wgt::TextureDescriptor {
                    label: None,
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgt::TextureDimension::D2,
                    format,
                    usage: wgt::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: Vec::new(),
                    texture_binding_view_dimension: None,
                },
                wgt::TextureUses::PRESENT,
                true,
            )
        };
        if let Some(error) = error {
            return Err(error.to_string());
        }
        let view = texture.create_view(&Default::default());
        Ok(Self {
            native,
            texture,
            view,
            frame: 0,
            busy: 0,
            _charge: ledger::charge_surface(shared_bytes(width, height)),
        })
    }
}

pub(super) fn shared_bytes(width: u32, height: u32) -> u64 {
    u64::from(width) * u64::from(height) * 4
}
