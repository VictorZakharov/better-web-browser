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

/// How many presentation slots a canvas of this size gets.
///
/// One is shown and one is written. The rest hold frames whose descriptions are on their way to
/// the browser: two for a canvas up to 1080p, so that one drawing at 144 Hz may be about three
/// frames ahead, and one for a larger canvas, which would take most of the allowance otherwise.
pub fn slot_count(width: u32, height: u32) -> usize {
    let bytes = width as usize * height as usize * 4;
    if bytes * 4 <= MAX_SLOT_BYTES / 2 {
        4
    } else {
        3
    }
}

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

/// A producer's slot as `acquire_slot` sees it.
#[cfg(windows)]
pub struct SlotState<'a> {
    pub mutex: &'a windows::Win32::Graphics::Dxgi::IDXGIKeyedMutex,
    /// The key of the frame published in it, or 0 before the first.
    pub key: u64,
    /// Grows with every frame, in the order they were published.
    pub sequence: u64,
}

/// Takes ownership of the slot for a producer's next frame and returns its position.
///
/// A slot whose frame the browser has read comes first. Otherwise the oldest unread frame is
/// given up: its description may still be on its way to the browser, and the newer ones are
/// those that can still be shown. Taking any other slot lets a canvas that draws faster than
/// its frames travel overwrite each of them before it is read.
#[cfg(windows)]
pub fn acquire_slot<'a>(
    slots: impl Iterator<Item = (usize, SlotState<'a>)>,
) -> Result<Option<usize>, String> {
    let mut unread = Vec::new();
    for (index, slot) in slots {
        if try_acquire(slot.mutex, 0)? {
            return Ok(Some(index));
        }
        if slot.key != 0 {
            unread.push((index, slot));
        }
    }
    unread.sort_by_key(|(_, slot)| slot.sequence);
    for (index, slot) in unread {
        if try_acquire(slot.mutex, slot.key)? {
            return Ok(Some(index));
        }
    }
    Ok(None)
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
