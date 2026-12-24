//! Keyed-mutex presentation slots fed by shared Direct3D 12 textures.
use super::canvas::Canvas;
use super::convert;
use super::frames::Export;
use super::interop::Bridge;
use super::shared::{Shared, shared_bytes};
use crate::ledger;
use crate::owner::device::Device;
use breeze_platform::gpu_frame::{GpuFrame, SlotCharge, SlotState, acquire_slot, next_surface_id};
use wgpu_types as wgt;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Direct3D12::ID3D12Fence;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{IDXGIKeyedMutex, IDXGIResource};
use windows::core::Interface;

/// One shown, one possibly held by the compositor, one being written.
const SLOTS: usize = 3;
/// Frames on their way to a slot. The page may queue about as many, so the owner rarely waits.
const MAX_SHARED: usize = 3;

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
    /// Copy number after which this slot's newest copy is complete.
    writing: Option<u64>,
    /// Number of the frame in this slot.
    frame: u64,
}

pub(super) struct Exporter {
    /// Dropped first: it waits for the copies that use the textures below.
    bridge: Bridge,
    shared: Vec<Shared>,
    slots: Vec<Slot>,
    _charge: SlotCharge,
    width: u32,
    height: u32,
    latest: Option<usize>,
    /// The newest frame that reached a slot. Older ones are not shown any more.
    copied_frame: u64,
    /// The last copy whose completion somebody waits for.
    announced: u64,
}

fn text(error: windows::core::Error) -> String {
    error.to_string()
}

impl Exporter {
    /// `bridge` comes from the exporter of an earlier size. The page notices a resize as one
    /// slow frame if the presentation device is created again.
    fn new(
        device: &Device,
        bridge: Option<Bridge>,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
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
        let bridge = match bridge {
            Some(bridge) => bridge,
            None => Bridge::new(&device.raw_device)?,
        };
        let slots = (0..SLOTS)
            .map(|_| slot(&bridge, width, height))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            shared: Vec::new(),
            slots,
            _charge: charge,
            width,
            height,
            latest: None,
            copied_frame: bridge.rendered.value,
            announced: bridge.copied.value,
            bridge,
        })
    }

    /// Frees the textures of this size and returns the devices for the next one.
    ///
    /// A copy may still be reading them. Freeing a texture that Direct3D 12 shared with
    /// Direct3D 11 during such a copy faulted on the GPU, and the driver reset stopped every
    /// program on the machine for seconds.
    fn retire(self) -> Result<Bridge, String> {
        if !self.bridge.copied.finish(self.bridge.copied.value) {
            return Err("the presentation device stopped responding".into());
        }
        Ok(self.bridge)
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

    /// Chooses the texture for the next frame: one that Direct3D 11 is not reading and that
    /// holds no frame still to be shown.
    fn next_shared(&mut self, device: &Device) -> Result<usize, String> {
        let reached = self.bridge.copied.reached();
        if let Some(free) = self
            .shared
            .iter()
            .position(|shared| shared.busy <= reached && shared.frame <= self.copied_frame)
        {
            return Ok(free);
        }
        if self.shared.is_empty()
            || (self.shared.len() < MAX_SHARED
                && ledger::admits(shared_bytes(self.width, self.height)))
        {
            let shared = Shared::new(device, &self.bridge, self.width, self.height)?;
            self.shared.push(shared);
            return Ok(self.shared.len() - 1);
        }
        // Let the oldest frame finish and be copied. Replacing it at once could leave a busy
        // GPU without any frame that ever completes.
        let oldest = (0..self.shared.len())
            .min_by_key(|&index| self.shared[index].frame)
            .ok_or("no shared texture")?;
        let finished = self.bridge.rendered.finish(self.shared[oldest].frame);
        self.copy_to_slot()?;
        if !finished || !self.bridge.copied.finish(self.shared[oldest].busy) {
            return Err("the presentation device stopped responding".into());
        }
        Ok(oldest)
    }

    /// Whether a frame has not been copied to a slot yet.
    fn waiting(&self) -> bool {
        self.bridge.rendered.value > self.copied_frame
    }

    /// Starts copying the newest rendered frame, unless the compositor holds every other slot.
    ///
    /// The frame is complete before Direct3D 11 hears of it. If one device's queue waited for
    /// the other on the GPU, a driver could block for seconds while it allocates the textures
    /// of a new size, and then reset the presentation device.
    fn copy_to_slot(&mut self) -> Result<(), String> {
        let rendered = self.bridge.rendered.reached();
        let Some(newest) = self
            .shared
            .iter_mut()
            .filter(|shared| shared.frame > self.copied_frame && shared.frame <= rendered)
            .max_by_key(|shared| shared.frame)
        else {
            return Ok(());
        };
        let latest = self.latest;
        let reusable = self.slots.iter().enumerate().filter_map(|(index, slot)| {
            (latest != Some(index) && slot.writing.is_none()).then_some((
                index,
                SlotState {
                    mutex: &slot.mutex,
                    key: slot.key,
                    sequence: slot.frame,
                },
            ))
        });
        let Some(index) = acquire_slot(reusable)? else {
            return Ok(());
        };
        let slot = &mut self.slots[index];
        let copied = &mut self.bridge.copied;
        let context = &self.bridge.context;
        // SAFETY: both textures belong to this device, and Direct3D 12 has finished writing to
        // the shared one.
        let result = unsafe {
            context.CopyResource(&slot.texture, &newest.native.native11);
            context.Signal(&copied.fence11, copied.value + 1)
        };
        if let Err(error) = result {
            let _ = unsafe { slot.mutex.ReleaseSync(0) };
            return Err(text(error));
        }
        unsafe { context.Flush() };
        copied.value += 1;
        newest.busy = copied.value;
        self.copied_frame = newest.frame;
        slot.writing = Some(copied.value);
        slot.frame = newest.frame;
        Ok(())
    }

    fn complete(&mut self) -> Result<(), String> {
        let reached = self.bridge.copied.reached();
        if reached == u64::MAX || self.bridge.rendered.reached() == u64::MAX {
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
            let frame = slot.frame;
            if self
                .latest
                .is_none_or(|latest| self.slots[latest].frame < frame)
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
            frame: 0,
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
            .is_none_or(|exporter| (exporter.width, exporter.height) != extent)
        {
            // Release the old charge first; both sizes may not fit together.
            let bridge = match self.exporter.take() {
                Some(exporter) => Some(exporter.retire()?),
                None => None,
            };
            self.exporter = Some(Exporter::new(&device, bridge, extent.0, extent.1)?);
        }
        let conversion = self.conversion(wgt::TextureFormat::Bgra8Unorm);
        let exporter = self.exporter.as_mut().unwrap();
        exporter.complete()?;
        let buffer = self.buffer.as_ref().ok_or("no drawing buffer")?;
        let next = exporter.next_shared(&device)?;
        let shared = &mut exporter.shared[next];
        device.privately(|| {
            let encoder = device.native.create_command_encoder(&Default::default());
            device
                .converter
                .draw(&device, &encoder, &buffer.view, &shared.view, conversion);
            convert::hand_over(&encoder, &buffer.private);
            convert::hand_over(&encoder, &shared.texture);
            device.queue.submit(&[encoder.finish(&Default::default())]);
        })?;
        let rendered = &mut exporter.bridge.rendered;
        rendered.value += 1;
        // SAFETY: the queue and the fence belong to the same live device.
        unsafe { device.raw_queue.Signal(&rendered.fence12, rendered.value) }.map_err(text)?;
        shared.frame = rendered.value;
        Ok(Submitted::Fence(rendered.fence12.clone(), rendered.value))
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
        let progress = exporter.complete().and_then(|()| exporter.copy_to_slot());
        if progress.is_err() {
            self.fail_export();
            return Export::default();
        }
        Export {
            frame: exporter.frame(),
            pending: exporter.waiting() || exporter.slots.iter().any(|slot| slot.writing.is_some()),
            supported,
        }
    }

    /// A copy that was started since the last call, which `poll_export` can retire once the
    /// fence reaches the value.
    pub(super) fn started_copy(&mut self) -> Option<(ID3D12Fence, u64)> {
        let exporter = self.exporter.as_mut()?;
        let copied = &exporter.bridge.copied;
        (copied.value > exporter.announced).then(|| {
            exporter.announced = copied.value;
            (copied.fence12.clone(), copied.value)
        })
    }
}
