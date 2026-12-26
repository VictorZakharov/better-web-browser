//! One shared window or screen. Windows' own picker chooses it, and a thread turns its pictures
//! into frames; neither ever makes the window thread wait.
//!
//! https://learn.microsoft.com/windows/uwp/audio-video-camera/screen-capture

use super::pixels;
use crate::windows_app::browser_app::TabMessageRouter;
use crate::windows_app::platform::{Hwnd, PostMessageW};
use crate::windows_app::tabs::TabId;
use better_web_browser::renderer_protocol::MediaCaptureError;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCapturePicker,
    GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::UI::Shell::IInitializeWithWindow;
use windows::core::{IInspectable, Interface, Result};

/// Nothing arrives from a window that does not change. Its last picture is sent again this often,
/// for a video element that is attached later.
const REPEAT: Duration = Duration::from_millis(500);
/// At most thirty pictures a second.
const FRAME_INTERVAL: Duration = Duration::from_millis(33);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Frame {
    pub(super) sequence: u64,
    pub(super) timestamp_100ns: u64,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) nv12: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Status {
    Started,
    Failed(MediaCaptureError),
    /// The user closed the shared window or stopped sharing from Windows.
    Ended,
}

#[derive(Default)]
struct State {
    stopped: bool,
    arrived: bool,
    statuses: Vec<Status>,
    frame: Option<Frame>,
}

/// What the window thread and the capture share.
pub(super) struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    router: TabMessageRouter,
    tab: TabId,
}

impl Shared {
    pub(super) fn new(router: TabMessageRouter, tab: TabId) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::default(),
            changed: Condvar::new(),
            router,
            tab,
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub(super) fn stop(&self) {
        let mut state = self.state();
        *state = State {
            stopped: true,
            ..State::default()
        };
        self.changed.notify_all();
    }

    /// What happened since the last call, in order: the newest picture belongs after `Started`.
    pub(super) fn take(&self) -> (Vec<Status>, Option<Frame>) {
        let mut state = self.state();
        (std::mem::take(&mut state.statuses), state.frame.take())
    }

    pub(super) fn report(&self, status: Status) {
        let mut state = self.state();
        if state.stopped {
            return;
        }
        state.statuses.push(status);
        drop(state);
        self.wake();
    }

    /// A slow page never collects old pictures: a new one replaces what it has not taken.
    pub(super) fn publish(&self, frame: Frame) {
        let mut state = self.state();
        if state.stopped {
            return;
        }
        let waiting = state.frame.replace(frame).is_some();
        drop(state);
        if !waiting {
            self.wake();
        }
    }

    fn wake(&self) {
        if let Some(window) = self.router.destination(self.tab) {
            unsafe { PostMessageW(window as Hwnd, super::super::capture::WM_APP_CAPTURE, 0, 0) };
        }
    }

    fn arrived(&self) {
        self.state().arrived = true;
        self.changed.notify_all();
    }

    /// Waits for a picture or until the last one is due again. `None` once stopped.
    fn wait(&self) -> Option<bool> {
        let (mut state, _) = self
            .changed
            .wait_timeout_while(self.state(), REPEAT, |state| {
                !state.stopped && !state.arrived
            })
            .unwrap_or_else(|error| error.into_inner());
        (!state.stopped).then(|| std::mem::take(&mut state.arrived))
    }
}

/// Shows Windows' picker above `owner` and returns at once. The choice arrives on another thread.
pub(super) fn pick(owner: Hwnd, shared: Arc<Shared>) -> Result<()> {
    let picker = GraphicsCapturePicker::new()?;
    unsafe {
        picker
            .cast::<IInitializeWithWindow>()?
            .Initialize(windows::Win32::Foundation::HWND(owner.cast()))?;
    }
    picker
        .PickSingleItemAsync()?
        .when(move |choice| match choice {
            Ok(item) => {
                let worker = Arc::clone(&shared);
                let started = std::thread::Builder::new()
                    .name("breeze-display-capture".into())
                    .spawn(move || capture(&item, &worker));
                if started.is_err() {
                    shared.report(Status::Failed(MediaCaptureError::NotReadable));
                }
            }
            // A picker that is closed without a choice succeeds with no item.
            Err(error) if error.code().is_ok() => {
                shared.report(Status::Failed(MediaCaptureError::NotAllowed));
            }
            Err(_) => shared.report(Status::Failed(MediaCaptureError::NotReadable)),
        })
}

fn capture(item: &GraphicsCaptureItem, shared: &Arc<Shared>) {
    let mut started = false;
    if run(item, shared, &mut started).is_err() {
        shared.report(if started {
            Status::Ended
        } else {
            Status::Failed(MediaCaptureError::NotReadable)
        });
    }
}

struct Running {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// A running capture and what turns its pictures into frames. The capture closes before the
/// device that serves it.
struct Pictures {
    running: Running,
    device: IDirect3DDevice,
    reader: Reader,
    size: windows::Graphics::SizeInt32,
}

const PICTURE_FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

fn run(item: &GraphicsCaptureItem, shared: &Arc<Shared>, started: &mut bool) -> Result<()> {
    let mut pictures = Pictures::start(item, shared)?;
    *started = true;
    shared.report(Status::Started);

    let mut last: Option<Frame> = None;
    let mut sequence = 0;
    while let Some(arrived) = shared.wait() {
        let begun = std::time::Instant::now();
        if arrived {
            let Some(frame) = pictures.newest() else {
                continue;
            };
            if let Some(frame) = pictures.read(frame)? {
                last = Some(frame);
            }
        } else if let Some(last) = &mut last {
            last.timestamp_100ns += REPEAT.as_nanos() as u64 / 100;
        }
        if let Some(last) = &last {
            sequence += 1;
            shared.publish(Frame {
                sequence,
                ..last.clone()
            });
        }
        if arrived {
            std::thread::sleep(FRAME_INTERVAL.saturating_sub(begun.elapsed()));
        }
    }
    Ok(())
}

impl Pictures {
    fn start(item: &GraphicsCaptureItem, shared: &Arc<Shared>) -> Result<Self> {
        let reader = Reader::new()?;
        let device: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&reader.device.cast::<IDXGIDevice>()?)? }
                .cast()?;
        let size = item.Size()?;
        let pool =
            Direct3D11CaptureFramePool::CreateFreeThreaded(&device, PICTURE_FORMAT, 2, size)?;
        let running = Running {
            session: pool.CreateCaptureSession(item)?,
            pool,
        };
        let arrived = Arc::clone(shared);
        running.pool.FrameArrived(
            &TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |_, _| {
                arrived.arrived();
                Ok(())
            }),
        )?;
        let closed = Arc::clone(shared);
        item.Closed(
            &TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
                closed.report(Status::Ended);
                Ok(())
            }),
        )?;
        // Newer versions of Windows can pace the pictures themselves.
        let _ = running
            .session
            .SetMinUpdateInterval(windows::Foundation::TimeSpan {
                Duration: FRAME_INTERVAL.as_nanos() as i64 / 100,
            });
        running.session.StartCapture()?;
        Ok(Self {
            running,
            device,
            reader,
            size,
        })
    }

    /// Only the newest picture matters.
    fn newest(&self) -> Option<Direct3D11CaptureFrame> {
        let mut newest = None;
        while let Ok(frame) = self.running.pool.TryGetNextFrame() {
            newest = Some(frame);
        }
        newest
    }

    fn read(&mut self, frame: Direct3D11CaptureFrame) -> Result<Option<Frame>> {
        let content = frame.ContentSize()?;
        let picture = self
            .reader
            .read(&frame.Surface()?.cast()?, content.Width, content.Height)?;
        let timestamp = frame.SystemRelativeTime()?.Duration.max(1) as u64;
        drop(frame);
        if content != self.size && content.Width > 0 && content.Height > 0 {
            self.size = content;
            self.running
                .pool
                .Recreate(&self.device, PICTURE_FORMAT, 2, self.size)?;
        }
        Ok(picture.map(|picture| Frame {
            sequence: 0,
            timestamp_100ns: timestamp,
            width: picture.width,
            height: picture.height,
            nv12: picture.nv12,
        }))
    }
}

/// Copies pictures from the GPU.
struct Reader {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    staging: Option<(u32, u32, ID3D11Texture2D)>,
}

impl Reader {
    fn new() -> Result<Self> {
        let create = |driver| {
            let (mut device, mut context) = (None, None);
            unsafe {
                D3D11CreateDevice(
                    None,
                    driver,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )?;
            }
            Ok(Self {
                device: device.expect("a created device"),
                context: context.expect("the context of a created device"),
                staging: None,
            })
        };
        create(D3D_DRIVER_TYPE_HARDWARE)
            .or_else(|_: windows::core::Error| create(D3D_DRIVER_TYPE_WARP))
    }

    /// The part of `surface` that holds the picture. A window that just grew has more to show
    /// than its texture holds; the next picture has the new size.
    fn read(
        &mut self,
        surface: &IDirect3DDxgiInterfaceAccess,
        width: i32,
        height: i32,
    ) -> Result<Option<pixels::Picture>> {
        let texture: ID3D11Texture2D = unsafe { surface.GetInterface()? };
        let mut description = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut description) };
        let width = (width.max(0) as u32).min(description.Width);
        let height = (height.max(0) as u32).min(description.Height);
        if width == 0 || height == 0 {
            return Ok(None);
        }
        let staging = match &self.staging {
            Some((held_width, held_height, staging))
                if (*held_width, *held_height) == (width, height) =>
            {
                staging.clone()
            }
            _ => {
                description.Width = width;
                description.Height = height;
                description.Usage = D3D11_USAGE_STAGING;
                description.BindFlags = 0;
                description.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                description.MiscFlags = 0;
                let mut staging = None;
                unsafe {
                    self.device
                        .CreateTexture2D(&description, None, Some(&mut staging))?;
                }
                let staging = staging.expect("a created texture");
                self.staging = Some((width, height, staging.clone()));
                staging
            }
        };
        let region = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: width,
            bottom: height,
            back: 1,
        };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .CopySubresourceRegion(&staging, 0, 0, 0, 0, &texture, 0, Some(&region));
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        }
        let pitch = mapped.RowPitch as usize;
        let length = pitch * (height as usize - 1) + width as usize * 4;
        // SAFETY: a mapped texture stays readable until `Unmap`, and each of its `height` rows
        // starts `RowPitch` bytes after the one before it.
        let bgra = unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), length) };
        let picture = pixels::convert(bgra, pitch, width, height);
        unsafe { self.context.Unmap(&staging, 0) };
        Ok(picture)
    }
}
