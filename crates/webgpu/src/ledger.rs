//! Process-wide admission for native GPU storage.
//!
//! Every realm in one renderer shares its Job memory limit, so buffers and
//! textures are charged by descriptor size before the driver allocates them.
//! A refused request becomes WebGPU's ordinary out-of-memory error.
use std::sync::{Arc, Mutex, Weak};
use wgpu_core::resource::{Buffer, Texture};
use wgpu_types as wgt;

/// Room kept inside the renderer Job for JavaScript, shader compilation and IPC.
const EMERGENCY_RESERVE: usize = 128 * 1024 * 1024;
/// Without a process sample, admit only a small amount of new storage.
const UNKNOWN_CEILING: u64 = 64 * 1024 * 1024;
const MINIMUM_CHARGE: u64 = 4 * 1024;

enum Owner {
    Buffer(Weak<Buffer>),
    Texture(Weak<Texture>),
    Surface(Weak<()>),
}

impl Owner {
    fn alive(&self) -> bool {
        match self {
            Self::Buffer(owner) => owner.strong_count() != 0,
            Self::Texture(owner) => owner.strong_count() != 0,
            Self::Surface(owner) => owner.strong_count() != 0,
        }
    }
}

struct Entry {
    owner: Owner,
    bytes: u64,
}

#[derive(Default)]
struct Ledger {
    entries: Vec<Entry>,
    bytes: u64,
    /// Sweep dead owners when this many entries exist, then double from there.
    sweep_at: usize,
}

impl Ledger {
    fn sweep(&mut self) {
        self.entries.retain(|entry| entry.owner.alive());
        self.bytes = self.entries.iter().map(|entry| entry.bytes).sum();
        self.sweep_at = (self.entries.len() * 2).max(256);
    }

    fn insert(&mut self, owner: Owner, bytes: u64) {
        if self.entries.len() >= self.sweep_at {
            self.sweep();
        }
        self.bytes = self.bytes.saturating_add(bytes);
        self.entries.push(Entry { owner, bytes });
    }

    fn admits(&mut self, growth: u64, limits: Limits) -> bool {
        let growth = growth.max(MINIMUM_CHARGE);
        if self.fits(growth, limits) {
            return true;
        }
        self.sweep();
        self.fits(growth, limits)
    }

    fn fits(&self, growth: u64, limits: Limits) -> bool {
        self.bytes
            .checked_add(growth)
            .is_some_and(|total| total <= limits.total)
            && growth <= limits.headroom
    }
}

#[derive(Clone, Copy)]
struct Limits {
    total: u64,
    headroom: u64,
}

impl Limits {
    fn current(charged: u64) -> Self {
        let budget = breeze_platform::renderer_budget::current();
        let headroom = match breeze_platform::process_memory::current() {
            Some(sample) => budget
                .bytes()
                .saturating_sub(EMERGENCY_RESERVE)
                .saturating_sub(sample.private) as u64,
            None => UNKNOWN_CEILING.saturating_sub(charged),
        };
        Self {
            total: budget.webgpu_bytes() as u64,
            headroom,
        }
    }
}

static LEDGER: Mutex<Ledger> = Mutex::new(Ledger {
    entries: Vec::new(),
    bytes: 0,
    sweep_at: 256,
});

fn lock() -> std::sync::MutexGuard<'static, Ledger> {
    LEDGER.lock().unwrap_or_else(|error| error.into_inner())
}

pub(crate) fn admits(bytes: u64) -> bool {
    let mut ledger = lock();
    let limits = Limits::current(ledger.bytes);
    ledger.admits(bytes, limits)
}

/// Forget storage whose last handle is gone, so totals follow releases.
pub(crate) fn sweep() {
    lock().sweep();
}

/// D3D12 places every buffer at a multiple of this alignment, so a small one occupies all of it.
const BUFFER_PLACEMENT: u64 = 64 * 1024;

pub(crate) fn charge_buffer(buffer: &Arc<Buffer>, bytes: u64) {
    let bytes = bytes.max(1).next_multiple_of(BUFFER_PLACEMENT);
    lock().insert(Owner::Buffer(Arc::downgrade(buffer)), bytes);
}

pub(crate) fn charge_texture(texture: &Arc<Texture>, bytes: u64) {
    lock().insert(Owner::Texture(Arc::downgrade(texture)), bytes);
}

/// Charge storage owned outside wgpu-core until the returned token drops.
pub(crate) fn charge_surface(bytes: u64) -> Arc<()> {
    let token = Arc::new(());
    lock().insert(Owner::Surface(Arc::downgrade(&token)), bytes);
    token
}

/// `destroy()` releases storage even while other objects keep the handle.
pub(crate) fn release_buffer(buffer: &Arc<Buffer>) {
    release(
        |owner| matches!(owner, Owner::Buffer(weak) if std::ptr::eq(weak.as_ptr(), Arc::as_ptr(buffer))),
    );
}

pub(crate) fn release_texture(texture: &Arc<Texture>) {
    release(
        |owner| matches!(owner, Owner::Texture(weak) if std::ptr::eq(weak.as_ptr(), Arc::as_ptr(texture))),
    );
}

fn release(matches: impl Fn(&Owner) -> bool) {
    let mut ledger = lock();
    // Recently created resources are the usual targets of an explicit destroy.
    if let Some(index) = ledger
        .entries
        .iter()
        .rposition(|entry| matches(&entry.owner))
    {
        let entry = ledger.entries.swap_remove(index);
        ledger.bytes = ledger.bytes.saturating_sub(entry.bytes);
    }
}

pub(crate) fn charged_bytes() -> u64 {
    let mut ledger = lock();
    ledger.sweep();
    ledger.bytes
}

/// Upper bound of the texel storage of every mip level, layer and sample.
pub(crate) fn texture_bytes(desc: &wgt::TextureDescriptor<(), ()>) -> u64 {
    let (block_width, block_height) = desc.format.block_dimensions();
    let block = u64::from(desc.format.block_copy_size(None).unwrap_or(8));
    let volume = desc.dimension == wgt::TextureDimension::D3;
    let mut total = 0_u64;
    for level in 0..desc.mip_level_count.min(32) {
        let width = u64::from((desc.size.width >> level).max(1).div_ceil(block_width));
        let height = u64::from((desc.size.height >> level).max(1).div_ceil(block_height));
        let depth = if volume {
            u64::from((desc.size.depth_or_array_layers >> level).max(1))
        } else {
            u64::from(desc.size.depth_or_array_layers)
        };
        total = total.saturating_add(
            width
                .saturating_mul(height)
                .saturating_mul(depth)
                .saturating_mul(block),
        );
    }
    total.saturating_mul(u64::from(desc.sample_count.max(1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits {
        total: 100 * 1024,
        headroom: 60 * 1024,
    };

    #[test]
    fn dead_owners_are_swept_before_a_request_is_refused() {
        let mut ledger = Ledger::default();
        let token = Arc::new(());
        ledger.insert(Owner::Surface(Arc::downgrade(&token)), 90 * 1024);
        assert!(!ledger.admits(20 * 1024, LIMITS));
        drop(token);
        assert!(ledger.admits(20 * 1024, LIMITS));
        assert_eq!(ledger.bytes, 0);
    }

    #[test]
    fn headroom_and_overflow_refuse_growth() {
        let mut ledger = Ledger::default();
        assert!(ledger.admits(60 * 1024, LIMITS));
        assert!(!ledger.admits(61 * 1024, LIMITS));
        assert!(!ledger.admits(u64::MAX, LIMITS));
        // Tiny objects still cost a driver allocation record.
        assert!(!ledger.admits(
            1,
            Limits {
                total: 1024,
                headroom: 1024
            }
        ));
    }

    #[test]
    fn texture_storage_counts_mips_layers_samples_and_blocks() {
        let mut desc = wgt::TextureDescriptor {
            label: (),
            size: wgt::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 2,
            },
            mip_level_count: 3,
            sample_count: 1,
            dimension: wgt::TextureDimension::D2,
            format: wgt::TextureFormat::Rgba8Unorm,
            usage: wgt::TextureUsages::empty(),
            view_formats: (),
            texture_binding_view_dimension: None,
        };
        assert_eq!(texture_bytes(&desc), (16 + 4 + 1) * 4 * 2);
        desc.dimension = wgt::TextureDimension::D3;
        assert_eq!(texture_bytes(&desc), (32 + 4 + 1) * 4);
        desc.format = wgt::TextureFormat::Bc1RgbaUnorm;
        desc.mip_level_count = 1;
        assert_eq!(texture_bytes(&desc), 16);
    }
}
