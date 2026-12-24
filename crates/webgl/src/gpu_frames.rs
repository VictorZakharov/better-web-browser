//! GPU-only copies into bounded, immutable-until-handoff presentation slots.
use super::{WebGl, context::SharedSurface, gl};
use breeze_platform::gpu_frame::{
    GpuFrame, SlotCharge, SlotState, acquire_slot, next_surface_id, slot_count, try_acquire,
};
use windows::{Win32::Graphics::Dxgi::IDXGIDevice, core::Interface};

#[cfg(test)]
mod command_samples;
mod completion;
mod copy;
mod publication;
pub(crate) use publication::Export;
#[cfg(test)]
mod async_tests;
#[cfg(test)]
mod tests;

struct Slot {
    surface: SharedSurface,
    id: u64,
    key: u64,
    completion: Option<completion::Completion>,
    sequence: u64,
}
pub(super) struct Pool {
    slots: Vec<Slot>,
    width: u32,
    height: u32,
    adapter_low: u32,
    adapter_high: i32,
    latest: Option<usize>,
    sequence: u64,
    charge: SlotCharge,
    copy: copy::Renderer,
}

impl Pool {
    fn new(context: &WebGl) -> Result<Self, String> {
        let width = context.surface.width;
        let height = context.surface.height;
        let device = context.native.d3d_device()?;
        let dxgi: IDXGIDevice = device.cast().map_err(|error| error.to_string())?;
        let desc = unsafe { dxgi.GetAdapter().and_then(|adapter| adapter.GetDesc()) }
            .map_err(|error| error.to_string())?;
        let copy = copy::Renderer::new(&context.native)?;
        let (slots, charge) = Self::allocate_slots(context, width, height)?;
        Ok(Self {
            slots,
            width,
            height,
            adapter_low: desc.AdapterLuid.LowPart,
            adapter_high: desc.AdapterLuid.HighPart,
            latest: None,
            sequence: 0,
            charge,
            copy,
        })
    }

    fn resize(&mut self, context: &WebGl) -> Result<(), String> {
        self.finish_pending()?;
        // Extent changes replace storage, not the shared EGL context or its
        // conversion program. Release private bindings to retired source data
        // before allocating replacement slots within the same finite budget.
        self.copy.detach_sources()?;
        self.slots.clear();
        self.charge.release();
        self.latest = None;
        let (width, height) = (context.surface.width, context.surface.height);
        let (slots, charge) = Self::allocate_slots(context, width, height)?;
        self.slots = slots;
        self.charge = charge;
        self.width = width;
        self.height = height;
        self.sequence = 0;
        Ok(())
    }

    fn allocate_slots(
        context: &WebGl,
        width: u32,
        height: u32,
    ) -> Result<(Vec<Slot>, SlotCharge), String> {
        let count = slot_count(width, height);
        let bytes = width as usize * height as usize * 4 * count;
        let charge =
            SlotCharge::reserve(bytes).ok_or("GPU frame slots exceed the renderer budget")?;
        let mut slots = Vec::with_capacity(count);
        for _ in 0..count {
            slots.push(Slot {
                surface: context.native.shared_surface(width, height)?,
                id: next_surface_id()?,
                key: 0,
                completion: None,
                sequence: 0,
            });
        }
        Ok((slots, charge))
    }
}

#[path = "gpu_frames/fallback.rs"]
mod fallback;
