//! Pointer-free metadata for a bounded, producer-owned DXGI presentation surface.
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuFrame {
    pub surface: u64,
    pub handle: u64,
    pub key: u64,
    pub width: u32,
    pub height: u32,
    pub adapter_low: u32,
    pub adapter_high: i32,
}

/// Native bytes all presentation slots of one renderer may occupy. WebGL and
/// WebGPU canvases draw from the same allowance.
const MAX_SLOT_BYTES: usize = 64 * 1024 * 1024;
static NEXT_SURFACE: AtomicU64 = AtomicU64::new(1);
static SLOT_BYTES: AtomicUsize = AtomicUsize::new(0);

/// The browser caches opened surfaces by this identity, so every producer in
/// the process must allocate from one sequence.
pub fn next_surface_id() -> Result<u64, String> {
    NEXT_SURFACE
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .map_err(|_| "GPU surface identity exhausted".into())
}

/// Presentation storage currently reserved by every canvas of this process.
pub fn resident_slot_bytes() -> usize {
    SLOT_BYTES.load(Ordering::Relaxed)
}

/// Reserved presentation storage, returned when dropped.
pub struct SlotCharge(usize);

impl SlotCharge {
    pub fn reserve(bytes: usize) -> Option<Self> {
        SLOT_BYTES
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current
                    .checked_add(bytes)
                    .filter(|total| *total <= MAX_SLOT_BYTES)
            })
            .ok()
            .map(|_| Self(bytes))
    }

    pub fn release(&mut self) {
        SLOT_BYTES.fetch_sub(std::mem::take(&mut self.0), Ordering::Relaxed);
    }
}

impl Drop for SlotCharge {
    fn drop(&mut self) {
        self.release();
    }
}

/// A shared Canvas texture as named by a presented document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentedGpuCanvas {
    pub url: String,
    pub frame: GpuFrame,
}

impl GpuFrame {
    pub fn validate(self) -> bool {
        self.surface != 0
            && self.handle != 0
            && self.key != 0
            && self.width != 0
            && self.height != 0
            && self.width <= 4096
            && self.height <= 4096
            && u64::from(self.width) * u64::from(self.height) <= 4 * 1024 * 1024
            && self.handle <= usize::MAX as u64
    }
}

#[cfg(windows)]
pub fn try_acquire(
    mutex: &windows::Win32::Graphics::Dxgi::IDXGIKeyedMutex,
    key: u64,
) -> Result<bool, String> {
    use windows::core::Interface;
    // WAIT_TIMEOUT and WAIT_ABANDONED are positive HRESULTs. Result::is_ok() is
    // insufficient; only S_OK owns the resource. Never wait on the UI thread.
    // https://learn.microsoft.com/windows/win32/api/dxgi/nf-dxgi-idxgikeyedmutex-acquiresync
    let result = unsafe { (mutex.vtable().AcquireSync)(mutex.as_raw(), key, 0) }.0;
    acquire_result(result)
}

#[cfg(windows)]
fn acquire_result(result: i32) -> Result<bool, String> {
    match result {
        0 => Ok(true),
        258 => Ok(false),
        _ => Err(format!(
            "shared GPU surface acquisition failed: {result:#x}"
        )),
    }
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn keyed_mutex_timeout_and_abandonment_do_not_grant_ownership() {
        assert_eq!(super::acquire_result(0), Ok(true));
        assert_eq!(super::acquire_result(258), Ok(false));
        assert!(super::acquire_result(128).is_err());
        assert!(super::acquire_result(1).is_err());
        assert!(super::acquire_result(-1).is_err());
    }
}
