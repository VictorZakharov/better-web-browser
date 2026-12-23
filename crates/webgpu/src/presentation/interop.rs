//! Direct3D 12 textures shared with a Direct3D 11 device on the same adapter.
//!
//! The browser composites Canvas frames through keyed-mutex Direct3D 11
//! surfaces. Direct3D 12 cannot own a keyed mutex, so a frame crosses once
//! through an NT-handle texture and a shared fence, then one GPU copy.
//! <https://learn.microsoft.com/windows/win32/direct3d12/shared-heaps>
use windows::Win32::Foundation::{CloseHandle, GENERIC_ALL, HANDLE, HMODULE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter1, IDXGIFactory4,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface, PCWSTR};

struct SharedHandle(HANDLE);
impl Drop for SharedHandle {
    fn drop(&mut self) {
        // SAFETY: CreateSharedHandle returned this owned kernel handle.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn message(context: &str) -> impl Fn(windows::core::Error) -> String + '_ {
    move |error| format!("{context}: {error}")
}

/// A driver that takes longer is not going to finish.
const FINISH_TIMEOUT_MS: u32 = 2_000;

/// A fence that both devices can wait for and only one of them signals.
///
/// A signal may lower a fence. If both devices signalled the same one, a late signal could undo
/// a later one, and whoever waits for that value would wait until the driver is reset.
pub(super) struct Timeline {
    pub(super) fence12: ID3D12Fence,
    pub(super) fence11: ID3D11Fence,
    /// The last value the signalling device was given.
    pub(super) value: u64,
}

impl Timeline {
    fn new(device12: &ID3D12Device, device11: &ID3D11Device5) -> Result<Self, String> {
        // SAFETY: both devices are live, the out-pointer refers to a live local, and the
        // handle is closed after Direct3D 11 has taken its own reference to the fence.
        unsafe {
            let fence12: ID3D12Fence = device12
                .CreateFence(0, D3D12_FENCE_FLAG_SHARED)
                .map_err(message("create the shared fence"))?;
            let handle = SharedHandle(
                device12
                    .CreateSharedHandle(&fence12, None, GENERIC_ALL.0, PCWSTR::null())
                    .map_err(message("share the fence"))?,
            );
            let mut fence11 = None;
            device11
                .OpenSharedFence(handle.0, &mut fence11)
                .map_err(message("open the shared fence"))?;
            Ok(Self {
                fence12,
                fence11: fence11.ok_or("Direct3D 11 returned no fence")?,
                value: 0,
            })
        }
    }

    pub(super) fn reached(&self) -> u64 {
        // SAFETY: querying a live fence has no preconditions.
        unsafe { self.fence12.GetCompletedValue() }
    }

    /// Blocks until the work up to `value` is done; false if it does not finish.
    pub(super) fn finish(&self, value: u64) -> bool {
        if self.reached() >= value {
            return true;
        }
        // SAFETY: the fence is live, and the event outlives the wait for it. After a timeout
        // the event is leaked, because the fence may still signal it.
        unsafe {
            let Ok(event) = CreateEventW(None, true, false, None) else {
                return false;
            };
            let armed = self.fence12.SetEventOnCompletion(value, event).is_ok();
            let done = armed && WaitForSingleObject(event, FINISH_TIMEOUT_MS) == WAIT_OBJECT_0;
            if done || !armed {
                let _ = CloseHandle(event);
            }
            done
        }
    }
}

/// One Direct3D 11 device paired with one Direct3D 12 device by adapter.
pub(super) struct Bridge {
    pub(super) device: ID3D11Device5,
    pub(super) context: ID3D11DeviceContext4,
    /// Frames that Direct3D 12 has rendered.
    pub(super) rendered: Timeline,
    /// Copies that Direct3D 11 has made of them.
    pub(super) copied: Timeline,
    pub(super) adapter_low: u32,
    pub(super) adapter_high: i32,
}

impl Drop for Bridge {
    /// Releasing the Direct3D 11 device abandons the copies it has queued, and the fence would
    /// never reach their values. Whoever waits for this fence would then wait forever.
    fn drop(&mut self) {
        self.copied.finish(self.copied.value);
    }
}

pub(super) struct SharedTexture {
    pub(super) native12: ID3D12Resource,
    pub(super) native11: ID3D11Texture2D,
}

impl Bridge {
    pub(super) fn new(device12: &ID3D12Device) -> Result<Self, String> {
        // SAFETY: every out-pointer below refers to a live local, and all COM
        // interfaces are owned by the returned smart pointers.
        unsafe {
            let luid = device12.GetAdapterLuid();
            let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))
                .map_err(message("DXGI factory"))?;
            let adapter: IDXGIAdapter1 = factory
                .EnumAdapterByLuid(luid)
                .map_err(message("find the Direct3D 12 adapter"))?;
            let mut device = None;
            let mut context = None;
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .map_err(message("create the presentation device"))?;
            let device: ID3D11Device5 = device
                .ok_or("Direct3D 11 returned no device")?
                .cast()
                .map_err(message("Direct3D 11.4 device"))?;
            let context: ID3D11DeviceContext4 = context
                .ok_or("Direct3D 11 returned no context")?
                .cast()
                .map_err(message("Direct3D 11.4 context"))?;
            Ok(Self {
                rendered: Timeline::new(device12, &device)?,
                copied: Timeline::new(device12, &device)?,
                device,
                context,
                adapter_low: luid.LowPart,
                adapter_high: luid.HighPart,
            })
        }
    }

    pub(super) fn texture(
        &self,
        device12: &ID3D12Device,
        width: u32,
        height: u32,
    ) -> Result<SharedTexture, String> {
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(width),
            Height: height,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET
                | D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS,
            ..Default::default()
        };
        // SAFETY: the descriptors outlive the calls; the NT handle is closed
        // after Direct3D 11 has taken its own reference to the allocation.
        unsafe {
            let mut native12: Option<ID3D12Resource> = None;
            device12
                .CreateCommittedResource(
                    &heap,
                    D3D12_HEAP_FLAG_SHARED,
                    &desc,
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &mut native12,
                )
                .map_err(message("create the shared texture"))?;
            let native12 = native12.ok_or("Direct3D 12 returned no texture")?;
            let handle = SharedHandle(
                device12
                    .CreateSharedHandle(&native12, None, GENERIC_ALL.0, PCWSTR::null())
                    .map_err(message("share the texture"))?,
            );
            let native11 = self
                .device
                .OpenSharedResource1(handle.0)
                .map_err(message("open the shared texture"))?;
            Ok(SharedTexture { native12, native11 })
        }
    }
}

#[cfg(test)]
mod tests;
