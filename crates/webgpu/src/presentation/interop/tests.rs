use super::*;
use crate::backend;
use std::sync::Arc;
use wgpu_core::api::Dx12;
use wgpu_core::command::{
    LoadOp, RenderPassColorAttachment, ResolvedRenderPassDescriptor, StoreOp,
};
use wgpu_types as wgt;

fn render_and_read(fallback: bool) -> Option<Vec<u8>> {
    let instance = backend::instance();
    let adapters = instance
        .request_adapters(&wgt::RequestAdapterOptions::default(), wgt::Backends::DX12)
        .unwrap();
    let adapter = adapters
        .into_iter()
        .find(|a| (a.get_info().device_type == wgt::DeviceType::Cpu) == fallback)?;
    println!("{:?}", adapter.get_info());
    let (device, queue) = adapter
        .request_device(&wgt::DeviceDescriptor::default())
        .unwrap();
    let raw = unsafe { device.clone().as_hal::<Dx12>() }
        .unwrap()
        .raw_device()
        .clone();
    let bridge = Bridge::new(&raw).unwrap();
    let shared = bridge.texture(&raw, 4, 2).unwrap();
    let size = wgt::Extent3d {
        width: 4,
        height: 2,
        depth_or_array_layers: 1,
    };
    let hal = unsafe {
        wgpu_hal::dx12::Device::texture_from_raw(
            shared.native12.clone(),
            wgt::TextureFormat::Bgra8Unorm,
            wgt::TextureDimension::D2,
            size,
            1,
            1,
            None,
        )
    };
    let desc = wgt::TextureDescriptor {
        label: None,
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgt::TextureDimension::D2,
        format: wgt::TextureFormat::Bgra8Unorm,
        usage: wgt::TextureUsages::RENDER_ATTACHMENT,
        view_formats: vec![],
        texture_binding_view_dimension: None,
    };
    let (texture, error) = unsafe {
        device.create_texture_from_hal(Box::new(hal), &desc, wgt::TextureUses::PRESENT, false)
    };
    assert!(error.is_none(), "{error:?}");
    let view = texture.create_view(&Default::default());
    let encoder = device.create_command_encoder(&Default::default());
    let mut pass = encoder.begin_render_pass(ResolvedRenderPassDescriptor {
        label: None,
        color_attachments: vec![Some(RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            load_op: LoadOp::Clear(wgt::Color {
                r: 1.0,
                g: 0.2,
                b: 0.0,
                a: 1.0,
            }),
            store_op: StoreOp::Store,
        })]
        .into(),
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.end();
    encoder.transition_resources(
        std::iter::empty(),
        std::iter::once(wgt::TextureTransition {
            texture: texture.clone(),
            selector: None,
            state: wgt::TextureUses::PRESENT,
        }),
    );
    let commands = encoder.finish(&Default::default());
    unsafe { queue.clone().as_hal::<Dx12>() }
        .unwrap()
        .add_signal_fence(bridge.rendered.fence12.clone(), 1);
    queue.submit(&[commands]);
    let _keep: Arc<_> = texture;
    unsafe {
        bridge.context.Wait(&bridge.rendered.fence11, 1).unwrap();
        let mut description = D3D11_TEXTURE2D_DESC::default();
        shared.native11.GetDesc(&mut description);
        description.Usage = D3D11_USAGE_STAGING;
        description.BindFlags = 0;
        description.MiscFlags = 0;
        description.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut staging = None;
        bridge
            .device
            .CreateTexture2D(&description, None, Some(&mut staging))
            .unwrap();
        let staging = staging.unwrap();
        bridge.context.CopyResource(&staging, &shared.native11);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        bridge
            .context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .unwrap();
        let mut bytes = Vec::new();
        for row in 0..2 {
            bytes.extend_from_slice(std::slice::from_raw_parts(
                (mapped.pData as *const u8).add(row * mapped.RowPitch as usize),
                16,
            ));
        }
        bridge.context.Unmap(&staging, 0);
        Some(bytes)
    }
}

#[test]
fn hardware_frames_cross_to_direct3d_11_after_the_fence() {
    if let Some(bytes) = render_and_read(false) {
        assert_eq!(bytes, [0, 51, 255, 255].repeat(8));
    }
}

#[test]
fn software_probe() {
    println!("{:?}", render_and_read(true));
}

/// Direct3D 12 can be frames ahead of the copies, whose numbers must not take it back.
#[test]
fn a_late_copy_does_not_undo_a_rendered_frame() {
    let adapter = backend::instance()
        .request_adapters(&wgt::RequestAdapterOptions::default(), wgt::Backends::DX12)
        .unwrap()
        .into_iter()
        .find(|adapter| adapter.get_info().device_type == wgt::DeviceType::Cpu)
        .unwrap();
    let (device, _queue) = adapter
        .request_device(&wgt::DeviceDescriptor::default())
        .unwrap();
    let raw = unsafe { device.clone().as_hal::<Dx12>() }
        .unwrap()
        .raw_device()
        .clone();
    let bridge = Bridge::new(&raw).unwrap();
    unsafe {
        bridge.rendered.fence12.Signal(3).unwrap();
        bridge.context.Wait(&bridge.rendered.fence11, 3).unwrap();
        bridge.context.Signal(&bridge.copied.fence11, 1).unwrap();
        bridge.context.Flush();
    }
    assert!(bridge.copied.finish(1));
    assert_eq!((bridge.rendered.reached(), bridge.copied.reached()), (3, 1));
}
