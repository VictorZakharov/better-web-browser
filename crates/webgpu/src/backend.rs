//! The only place that selects a graphics backend, adapter and shader compiler.
use crate::shader_compiler;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use wgpu_core::instance::{Adapter, Instance};
use wgpu_types as wgt;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW};
use windows::core::w;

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
    let instance = Instance::new(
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
    );
    keep_direct3d_loaded();
    instance
}

/// Keeps Direct3D 12 loaded until the process exits.
///
/// An instance unloads the library when the last object made from it is gone. Fences and
/// textures are COM objects whose code is in that library, and some outlive the instance: the
/// thread waiting on a completion fence (`owner::device::Waiter`) still holds it after its
/// realm has stopped, and called into the unloaded library.
fn keep_direct3d_loaded() {
    let mut module = HMODULE::default();
    // SAFETY: the name is a static string and `module` outlives the call. Pinning a module that
    // is not loaded fails without an effect, and no object needs it then.
    let _ =
        unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_PIN, w!("d3d12.dll"), &mut module) };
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

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;

    #[test]
    fn direct3d_stays_loaded_after_the_last_instance() {
        drop(instance());
        let loaded = || unsafe { GetModuleHandleW(w!("d3d12.dll")) };
        // Releases more references than anything still running can hold; only a pinned module
        // ignores them.
        for _ in 0..64 {
            let module = loaded().expect("Direct3D 12 stays loaded");
            // SAFETY: the module is pinned, so its count is not changed.
            let _ = unsafe { FreeLibrary(module) };
        }
        assert!(loaded().is_ok());
    }
}
