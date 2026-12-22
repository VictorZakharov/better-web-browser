//! The only place that selects a graphics backend, adapter and shader compiler.
use crate::shader_compiler;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use wgpu_core::instance::{Adapter, Instance};
use wgpu_types as wgt;

static SOFTWARE_ONLY: AtomicBool = AtomicBool::new(false);

/// Use the deterministic WARP adapter for every later request in this process.
/// Test-only for dependent crates; production never calls it.
#[doc(hidden)]
pub fn select_software_for_tests() {
    SOFTWARE_ONLY.store(true, Ordering::Relaxed);
}

pub(crate) fn software_only() -> bool {
    cfg!(test) || SOFTWARE_ONLY.load(Ordering::Relaxed)
}

pub(crate) fn instance() -> Arc<Instance> {
    breeze_platform::test_resources::require_native_gpu();
    Instance::new(
        "breeze",
        wgt::InstanceDescriptor {
            backends: wgt::Backends::DX12,
            // Validate indirect arguments and hide everything WebGPU does not
            // define. Driver debug layers stay off: they need an SDK component.
            flags: wgt::InstanceFlags::VALIDATION_INDIRECT_CALL
                | wgt::InstanceFlags::AUTOMATIC_TIMESTAMP_NORMALIZATION
                | wgt::InstanceFlags::STRICT_WEBGPU_COMPLIANCE,
            memory_budget_thresholds: wgt::MemoryBudgetThresholds::default(),
            backend_options: wgt::BackendOptions {
                dx12: wgt::Dx12BackendOptions {
                    shader_compiler: match shader_compiler::loaded() {
                        Some(path) => wgt::Dx12Compiler::DynamicDxc {
                            dxc_path: path.into(),
                        },
                        None => wgt::Dx12Compiler::Fxc,
                    },
                    ..Default::default()
                },
                ..Default::default()
            },
            display: None,
        },
        None,
    )
}

pub(crate) fn adapter(
    instance: &Arc<Instance>,
    power_preference: wgt::PowerPreference,
    force_fallback_adapter: bool,
) -> Option<Arc<Adapter>> {
    let fallback = force_fallback_adapter || software_only();
    let adapters = instance
        .request_adapters(
            &wgt::RequestAdapterOptions {
                power_preference,
                force_fallback_adapter: fallback,
                compatible_surface: None,
                // `owner::limits` buckets instead: every upstream bucket needs
                // subgroups, which the FXC compiler cannot provide.
                apply_limit_buckets: false,
            },
            wgt::Backends::DX12,
        )
        .ok()?;
    adapters
        .into_iter()
        .find(|adapter| (adapter.get_info().device_type == wgt::DeviceType::Cpu) == fallback)
}
