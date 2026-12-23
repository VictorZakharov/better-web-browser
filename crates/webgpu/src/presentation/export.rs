//! Keyed-mutex presentation slots fed by a shared Direct3D 12 texture.
use super::canvas::Canvas;
use super::convert;
use super::frames::Export;
use super::interop::{Bridge, SharedTexture};
use crate::owner::device::Device;
use breeze_platform::gpu_frame::{GpuFrame, SlotCharge, next_surface_id, try_acquire};
use std::sync::Arc;
use wgpu_core::resource::{Texture, TextureView};
use wgpu_types as wgt;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Direct3D12::ID3D12Fence;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{IDXGIKeyedMutex, IDXGIResource};
use windows::core::Interface;

/// One shown, one possibly held by the compositor, one being written.
const SLOTS: usize = 3;

pub(super) enum Submitted {
    Fence(ID3D12Fence, u64),
    Nothing,
}

struct Slot {
    texture: ID3D11Texture2D,
    mutex: IDXGIKeyedMutex,
    handle: u64,
    id: u64,
    key: u64,
    /// Fence value after which this slot's newest copy is complete.
    writing: Option<u64>,
    sequence: u64,
}

pub(super) struct Exporter {
    bridge: Bridge,
    shared: SharedTexture,
    texture: Arc<Texture>,
    view: Arc<TextureView>,
    slots: Vec<Slot>,
    _charge: SlotCharge,
    width: u32,
    height: u32,
    fence_value: u64,
    latest: Option<usize>,
    sequence: u64,
    /// The shared image is newer than every slot because none was free.
    waiting: bool,
}

fn text(error: windows::core::Error) -> String {
    error.to_string()
}

impl Exporter {
    fn new(device: &Device, width: u32, height: u32) -> Result<Self, String> {
        let probe = GpuFrame {
            surface: 1,
            handle: 1,
            key: 1,
            width,
            height,
            adapter_low: 0,
            adapter_high: 0,
        };
        if !probe.validate() {
            return Err("canvas exceeds the compositor surface limits".into());
        }
        let charge = SlotCharge::reserve(width as usize * height as usize * 4 * SLOTS)
            .ok_or("GPU frame slots exceed the renderer budget")?;
        let bridge = Bridge::new(&device.raw_device)?;
        let shared = bridge.texture(&device.raw_device, width, height)?;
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
                shared.native12.clone(),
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
        let slots = (0..SLOTS)
            .map(|_| slot(&bridge, width, height))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            bridge,
            shared,
            texture,
            view,
            slots,
            _charge: charge,
            width,
            height,
            fence_value: 0,
            latest: None,
            sequence: 0,
            waiting: false,
        })
    }

    fn frame(&self) -> Option<GpuFrame> {
        let slot = &self.slots[self.latest?];
        Some(GpuFrame {
            surface: slot.id,
            handle: slot.handle,
            key: slot.key,
            width: self.width,
            height: self.height,
            adapter_low: self.bridge.adapter_low,
            adapter_high: self.bridge.adapter_high,
        })
    }

    /// Copy the shared image into a free slot, ordered entirely on the GPU.
    /// Returns false when the compositor still holds every other slot.
    fn copy_to_slot(&mut self) -> Result<bool, String> {
        for index in 0..self.slots.len() {
            if self.latest == Some(index) || self.slots[index].writing.is_some() {
                continue;
            }
            let slot = &mut self.slots[index];
            if !try_acquire(&slot.mutex, 0)?
                && (slot.key == 0 || !try_acquire(&slot.mutex, slot.key)?)
            {
                continue;
            }
            let rendered = self.fence_value;
            let copied = rendered + 1;
            // SAFETY: both textures belong to this device, and the shared fence
            // orders the copy after the Direct3D 12 conversion pass.
            let result = unsafe {
                self.bridge
                    .context
                    .Wait(&self.bridge.fence11, rendered)
                    .map_err(text)
                    .and_then(|()| {
                        self.bridge
                            .context
                            .CopyResource(&slot.texture, &self.shared.native11);
                        self.bridge
                            .context
                            .Signal(&self.bridge.fence11, copied)
                            .map_err(text)
                    })
                    .map(|()| self.bridge.context.Flush())
            };
            if let Err(error) = result {
                let _ = unsafe { slot.mutex.ReleaseSync(0) };
                return Err(error);
            }
            self.fence_value = copied;
            self.sequence += 1;
            slot.writing = Some(copied);
            slot.sequence = self.sequence;
            return Ok(true);
        }
        Ok(false)
    }

    fn complete(&mut self) -> Result<(), String> {
        // SAFETY: querying a live fence has no preconditions.
        let reached = unsafe { self.bridge.fence12.GetCompletedValue() };
        if reached == u64::MAX {
            return Err("the presentation device was removed".into());
        }
        for index in 0..self.slots.len() {
            let slot = &mut self.slots[index];
            if slot.writing.is_none_or(|value| value > reached) {
                continue;
            }
            slot.writing = None;
            slot.key = slot.key.checked_add(1).ok_or("GPU frame key exhausted")?;
            // The key becomes visible only after every byte of the copy exists.
            unsafe { slot.mutex.ReleaseSync(slot.key) }.map_err(text)?;
            let sequence = slot.sequence;
            if self
                .latest
                .is_none_or(|latest| self.slots[latest].sequence < sequence)
            {
                self.latest = Some(index);
            }
        }
        Ok(())
    }
}

fn slot(bridge: &Bridge, width: u32, height: u32) -> Result<Slot, String> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        // The browser verifies this exact descriptor before compositing.
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX.0 as u32,
    };
    let mut texture = None;
    // SAFETY: the descriptor is live; the legacy share handle is owned by the
    // texture and is not a kernel handle to close.
    unsafe {
        bridge
            .device
            .CreateTexture2D(&desc, None, Some(&mut texture))
            .map_err(text)?;
        let texture: ID3D11Texture2D = texture.ok_or("Direct3D 11 returned no slot")?;
        let resource: IDXGIResource = texture.cast().map_err(text)?;
        let handle = resource.GetSharedHandle().map_err(text)?;
        Ok(Slot {
            mutex: texture.cast().map_err(text)?,
            texture,
            handle: handle.0 as usize as u64,
            id: next_surface_id()?,
            key: 0,
            writing: None,
            sequence: 0,
        })
    }
}

impl Canvas {
    /// Convert the finished drawing buffer and start its journey to a slot.
    pub(super) fn export(&mut self) -> Result<Submitted, String> {
        if self.export_failed || !self.device.presents_surfaces() || self.buffer.is_none() {
            return Ok(Submitted::Nothing);
        }
        let result = self.try_export();
        if result.is_err() {
            self.fail_export();
        }
        result
    }

    fn fail_export(&mut self) {
        // A canvas that once fails keeps using CPU snapshots. Retrying every
        // frame would alternate between two presentation paths.
        self.export_failed = true;
        self.exporter = None;
    }

    fn try_export(&mut self) -> Result<Submitted, String> {
        let device = self.device.clone();
        let extent = (self.desc.width, self.desc.height);
        if self
            .exporter
            .as_ref()
            .is_some_and(|exporter| (exporter.width, exporter.height) != extent)
        {
            // Release the old charge first; both sizes may not fit together.
            self.exporter = None;
        }
        if self.exporter.is_none() {
            self.exporter = Some(Exporter::new(&device, extent.0, extent.1)?);
        }
        let conversion = self.conversion(wgt::TextureFormat::Bgra8Unorm);
        let exporter = self.exporter.as_mut().unwrap();
        exporter.complete()?;
        let buffer = self.buffer.as_ref().ok_or("no drawing buffer")?;
        // The previous Direct3D 11 copy must finish reading the shared image.
        // SAFETY: the value was already submitted for signalling, so this
        // queue wait always ends.
        unsafe {
            device
                .raw_queue
                .Wait(&exporter.bridge.fence12, exporter.fence_value)
        }
        .map_err(text)?;
        device.privately(|| {
            let encoder = device.native.create_command_encoder(&Default::default());
            device
                .converter
                .draw(&device, &encoder, &buffer.view, &exporter.view, conversion);
            convert::hand_over(&encoder, &buffer.private);
            convert::hand_over(&encoder, &exporter.texture);
            device.queue.submit(&[encoder.finish(&Default::default())]);
        })?;
        exporter.fence_value += 1;
        unsafe {
            device
                .raw_queue
                .Signal(&exporter.bridge.fence12, exporter.fence_value)
        }
        .map_err(text)?;
        exporter.waiting = !exporter.copy_to_slot()?;
        Ok(Submitted::Fence(
            exporter.bridge.fence12.clone(),
            exporter.fence_value,
        ))
    }

    /// Retire completed copies and report what the compositor may show.
    pub(super) fn poll_export(&mut self) -> Export {
        let supported = !self.export_failed && self.device.presents_surfaces();
        let Some(exporter) = self.exporter.as_mut() else {
            return Export {
                supported,
                ..Export::default()
            };
        };
        let progress = exporter.complete().and_then(|()| {
            if exporter.waiting {
                exporter.waiting = !exporter.copy_to_slot()?;
            }
            Ok(())
        });
        if progress.is_err() {
            self.fail_export();
            return Export::default();
        }
        Export {
            frame: exporter.frame(),
            pending: exporter.waiting || exporter.slots.iter().any(|slot| slot.writing.is_some()),
            supported,
        }
    }
}
