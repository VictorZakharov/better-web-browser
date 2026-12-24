//! Starts the compositor's native devices off the window thread.
//
// Loading the driver and creating a device took 400 ms on a machine whose antivirus inspects
// every library, and the page waits for the window while that runs: a game froze the first time
// its canvas was composed, often in the middle of a full screen switch. The CPU painter keeps
// showing the page until the devices are ready.
use super::*;
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use windows::Win32::Graphics::DirectComposition::{DCompositionCreateDevice, IDCompositionDevice};

/// The LUID of a display adapter, or `None` for the default one.
type Adapter = Option<(u32, i32)>;

pub(super) struct Started {
    pub(super) device: Device,
    pub(super) composition: IDCompositionDevice,
}

struct Handoff(Started);

// SAFETY: D3D11 and DirectComposition devices are free-threaded. The D3D11 immediate context and
// the D2D device of a single-threaded factory may move between threads but not be used by two at
// once; the thread that made them sends them away and keeps nothing.
// https://learn.microsoft.com/windows/win32/direct3d11/overviews-direct3d-11-render-multi-thread-intro
unsafe impl Send for Handoff {}

#[derive(Default)]
pub(in crate::windows_app) struct Devices {
    starting: Option<(Adapter, Receiver<Result<Handoff, String>>)>,
}

impl Devices {
    /// The devices for `adapter` once they have started, which the first call sets off.
    pub(super) fn take(&mut self, adapter: Adapter) -> Option<Result<Started, String>> {
        if self
            .starting
            .as_ref()
            .is_none_or(|(started, _)| *started != adapter)
        {
            self.starting = Some((adapter, start(adapter)));
        }
        let result = match self.starting.as_ref()?.1.try_recv() {
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("the GPU compositor did not start".into()),
            Ok(result) => result.map(|handoff| handoff.0),
        };
        self.starting = None;
        Some(result)
    }

    pub(super) fn are_starting(&self) -> bool {
        self.starting.is_some()
    }
}

fn start(adapter: Adapter) -> Receiver<Result<Handoff, String>> {
    let (sender, receiver) = sync_channel(1);
    let create = move || {
        let device = Device::hardware(adapter)?;
        let dxgi: windows::Win32::Graphics::Dxgi::IDXGIDevice =
            device.d3d.cast().map_err(|error| error.to_string())?;
        let composition =
            unsafe { DCompositionCreateDevice(&dxgi) }.map_err(|error| error.to_string())?;
        Ok(Handoff(Started {
            device,
            composition,
        }))
    };
    // A thread that cannot start drops the sender, which reads as a failed start.
    let _ = std::thread::Builder::new()
        .name("gpu-compositor-start".into())
        .spawn(move || {
            let _ = sender.send(create());
        });
    receiver
}
