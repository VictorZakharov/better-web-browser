//! One `GPUDevice`: its queue, completion fence, callbacks and error routing.
use super::{Handled, Owner, Work};
use crate::events::{Events, describe};
use crate::presentation::Converter;
use crate::protocol::{Filter, Id};
use serde_json::{Value, json};
use std::cell::Cell;
use std::fmt;
use std::rc::Rc;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use wgpu_core::api::Dx12;
use wgpu_core::device::queue::Queue;
use wgpu_core::resource::Buffer;
use wgpu_types as wgt;
use wgpu_types::error::{ErrorFilter, ErrorType, WebGpuError};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_FENCE_FLAG_NONE, ID3D12CommandQueue, ID3D12Device, ID3D12Fence,
};

/// Typical private memory of an idle device: driver state and descriptor heaps.
pub(super) const DEVICE_BYTES: u64 = 48 * 1024 * 1024;

type NativeDevice = wgpu_core::device::Device;

/// An error whose WebGPU class is known but whose source is this crate.
#[derive(Debug)]
struct HostError {
    message: String,
    kind: ErrorType,
}
impl fmt::Display for HostError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}
impl std::error::Error for HostError {}
impl WebGpuError for HostError {
    fn webgpu_error_type(&self) -> ErrorType {
        self.kind
    }
}

/// Work whose callback has run. Payloads are read on the owner thread, after
/// wgpu-core has released the locks it holds around callbacks.
pub(super) enum Completed {
    Mapped {
        request: u64,
        /// Set for read mappings. A `MAP_WRITE` buffer only ever changes through
        /// mappings, so the bindings already hold its contents and reading
        /// slow write-combined memory back would be wasted work.
        buffer: Option<Arc<Buffer>>,
        offset: u64,
        size: u64,
        result: Result<(), String>,
    },
    WorkDone(u64),
}

pub(crate) struct Device {
    pub(crate) id: Id,
    pub(crate) native: Arc<NativeDevice>,
    pub(crate) queue: Arc<Queue>,
    pub(crate) raw_device: ID3D12Device,
    pub(crate) raw_queue: ID3D12CommandQueue,
    fence: ID3D12Fence,
    fence_value: Cell<u64>,
    armed: Cell<bool>,
    /// Submissions or callbacks exist that no armed fence value covers.
    dirty: Cell<bool>,
    outstanding: Cell<usize>,
    completed: Arc<Mutex<Vec<Completed>>>,
    lost: Arc<OnceLock<()>>,
    destroyed: Cell<bool>,
    /// The native allocations every device starts with.
    _charge: Arc<()>,
    events: Events,
    pub(crate) converter: Converter,
    software: bool,
}

impl Device {
    pub(super) fn new(
        id: Id,
        native: Arc<NativeDevice>,
        queue: Arc<Queue>,
        events: &Events,
        software: bool,
    ) -> Result<Rc<Self>, String> {
        // SAFETY: the instance enables only Direct3D 12, and the cloned COM
        // references do not outlive the wgpu device stored beside them.
        let (raw_device, raw_queue) = unsafe {
            let hal = native
                .clone()
                .as_hal::<Dx12>()
                .ok_or("the device is not a Direct3D 12 device")?;
            (hal.raw_device().clone(), hal.raw_queue().clone())
        };
        let fence = unsafe { raw_device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
            .map_err(|error| error.to_string())?;
        let sink = events.clone();
        native.on_uncaptured_error(Arc::new(move |error| sink.uncaptured(id, &error)));
        let lost = Arc::new(OnceLock::new());
        let (sink, once) = (events.clone(), lost.clone());
        native.set_device_lost_closure(Box::new(move |reason, message| {
            let reason = match reason {
                wgt::DeviceLostReason::Destroyed => "destroyed",
                wgt::DeviceLostReason::Unknown => "unknown",
            };
            push_lost(&sink, &once, id, reason, &message);
        }));
        Ok(Rc::new(Self {
            id,
            native,
            queue,
            raw_device,
            raw_queue,
            fence,
            fence_value: Cell::new(0),
            armed: Cell::new(false),
            dirty: Cell::new(false),
            outstanding: Cell::new(0),
            completed: Arc::default(),
            lost,
            destroyed: Cell::new(false),
            _charge: crate::ledger::charge_surface(DEVICE_BYTES),
            events: events.clone(),
            converter: Converter::default(),
            software,
        }))
    }

    pub(crate) fn report_lost(&self, message: &str) {
        push_lost(&self.events, &self.lost, self.id, "unknown", message);
    }

    /// The page dropped the device. A promise it still holds must settle even
    /// if the last submissions finish after this handle is gone.
    pub(super) fn released(&self) {
        if self.destroyed.get() {
            push_lost(&self.events, &self.lost, self.id, "destroyed", "");
        }
    }

    pub(crate) fn is_lost(&self) -> bool {
        self.lost.get().is_some() || !self.native.is_valid()
    }

    pub(crate) fn validation_error(&self, message: String) {
        self.error(message, ErrorType::Validation);
    }

    pub(crate) fn out_of_memory(&self, message: &str) {
        self.error(message.to_owned(), ErrorType::OutOfMemory);
    }

    pub(crate) fn error(&self, message: String, kind: ErrorType) {
        self.native
            .handle_error(HostError { message, kind }, None, "WebGPU");
    }

    pub(super) fn push_scope(&self, filter: Filter) {
        self.native.push_error_scope(match filter {
            Filter::Validation => ErrorFilter::Validation,
            Filter::OutOfMemory => ErrorFilter::OutOfMemory,
            Filter::Internal => ErrorFilter::Internal,
        });
    }

    /// Whether canvases of this device reach the compositor as GPU surfaces.
    /// The browser composites on hardware, and one surface cannot cross
    /// adapters. Unit tests still cover the path on the software adapter.
    pub(crate) fn presents_surfaces(&self) -> bool {
        (crate::backend::software_only() || !self.software) && !self.is_lost()
    }

    /// Run Breeze's own GPU work without exposing its errors to the page's
    /// error scopes or `uncapturederror` handlers.
    pub(crate) fn privately<T>(&self, work: impl FnOnce() -> T) -> Result<T, String> {
        match self.scoped(work) {
            (_, None) if self.is_lost() => Err("the GPU device is lost".into()),
            (value, None) => Ok(value),
            (_, Some(error)) => Err(error),
        }
    }

    /// Like `privately`, but the result is wanted whether or not it failed.
    pub(crate) fn silently<T>(&self, work: impl FnOnce() -> T) -> T {
        self.scoped(work).0
    }

    fn scoped<T>(&self, work: impl FnOnce() -> T) -> (T, Option<String>) {
        const FILTERS: [ErrorFilter; 3] = [
            ErrorFilter::Validation,
            ErrorFilter::OutOfMemory,
            ErrorFilter::Internal,
        ];
        for filter in FILTERS {
            self.native.push_error_scope(filter);
        }
        let value = work();
        let mut failure = None;
        for _ in FILTERS {
            if let Ok(Some(error)) = self.native.pop_error_scope() {
                failure.get_or_insert(error.to_string());
            }
        }
        (value, failure)
    }

    /// New GPU work or a new callback exists; cover it with a fence value.
    pub(crate) fn touch(&self) {
        self.dirty.set(true);
    }

    pub(super) fn expect_callback(&self) -> Arc<Mutex<Vec<Completed>>> {
        self.outstanding.set(self.outstanding.get() + 1);
        self.touch();
        self.completed.clone()
    }

    pub(super) fn woken(&self) {
        self.armed.set(false);
    }

    pub(super) fn arm(&self, waiter: &Waiter) {
        if self.armed.get() || !(self.dirty.get() || self.outstanding.get() != 0) {
            return;
        }
        let value = self.fence_value.get() + 1;
        self.fence_value.set(value);
        self.dirty.set(false);
        // SAFETY: a queue signal is ordered after every submission before it.
        if unsafe { self.raw_queue.Signal(&self.fence, value) }.is_ok()
            && waiter.wait(self.fence.clone(), value, Work::Wake(self.id))
        {
            self.armed.set(true);
        }
    }

    /// Run finished callbacks and publish their results. Never waits.
    pub(super) fn poll(&self, events: &Events) {
        let _ = self.native.poll(wgt::PollType::Poll);
        let completed = std::mem::take(
            &mut *self
                .completed
                .lock()
                .unwrap_or_else(|error| error.into_inner()),
        );
        self.outstanding
            .set(self.outstanding.get().saturating_sub(completed.len()));
        for completed in completed {
            match completed {
                Completed::WorkDone(request) => events.resolve(request, Value::Null),
                Completed::Mapped {
                    request,
                    buffer,
                    offset,
                    size,
                    result,
                } => match result.and_then(|()| {
                    buffer
                        .map(|buffer| super::buffers::read_mapped(&buffer, offset, size))
                        .transpose()
                }) {
                    Ok(bytes) => events.push_with(
                        json!({"event": "resolve", "request": request, "value": null}),
                        bytes,
                    ),
                    // <https://gpuweb.github.io/gpuweb/#dom-gpubuffer-mapasync>
                    Err(error) if self.is_lost() => events.reject(request, "AbortError", &error),
                    Err(error) => events.reject(request, "OperationError", &error),
                },
            }
        }
    }
}

fn push_lost(events: &Events, once: &OnceLock<()>, device: Id, reason: &str, message: &str) {
    if once.set(()).is_ok() {
        events
            .push(json!({"event": "lost", "device": device, "reason": reason, "message": message}));
    }
}

/// Blocks on completion fences so the owner sleeps between GPU events. The
/// thread touches only its fences, never wgpu-core state or locks.
pub(super) struct Waiter {
    owner: Sender<Work>,
    requests: OnceLock<Option<Sender<(ID3D12Fence, u64, Work)>>>,
}

impl Waiter {
    pub(super) fn new(owner: Sender<Work>) -> Self {
        Self {
            owner,
            requests: OnceLock::new(),
        }
    }

    /// Send `work` to the owner once `fence` reaches `value`.
    pub(super) fn wait(&self, fence: ID3D12Fence, value: u64, work: Work) -> bool {
        let requests = self.requests.get_or_init(|| {
            let (sender, receiver) = channel::<(ID3D12Fence, u64, Work)>();
            let owner = self.owner.clone();
            std::thread::Builder::new()
                .name("breeze-webgpu-fence".into())
                .stack_size(256 * 1024)
                .spawn(move || {
                    while let Ok((fence, value, work)) = receiver.recv() {
                        // SAFETY: a null event blocks this thread until the
                        // value is reached; device removal completes every fence.
                        let _ = unsafe { fence.SetEventOnCompletion(value, HANDLE::default()) };
                        if owner.send(work).is_err() {
                            break;
                        }
                    }
                })
                .ok()
                .map(|_| sender)
        });
        requests
            .as_ref()
            .is_some_and(|requests| requests.send((fence, value, work)).is_ok())
    }
}

impl Owner {
    pub(crate) fn wait_frame(&self, fence: ID3D12Fence, value: u64, canvas: Id) -> bool {
        self.waiter.wait(fence, value, Work::FrameReady(canvas))
    }

    /// The other waiter may be blocked on a frame that finishes later than this copy.
    pub(crate) fn wait_copy(&self, fence: ID3D12Fence, value: u64, canvas: Id) {
        self.copy_waiter
            .wait(fence, value, Work::RetryFrame(canvas));
    }

    pub(super) fn destroy_device(&mut self, id: Id) -> Handled {
        let device = self.objects.device(id)?;
        device.native.destroy();
        device.destroyed.set(true);
        for (canvas, state) in &mut self.canvases {
            if state.device() == id {
                state.lose_device();
                self.frames.remove(*canvas);
            }
        }
        device.touch();
        self.poll(&device);
        Ok(())
    }

    pub(super) fn pop_scope(&mut self, device: Id, request: u64) -> Handled {
        match self.objects.device(device)?.native.pop_error_scope() {
            Ok(error) => {
                let value = error.as_ref().map_or(Value::Null, describe);
                self.events.resolve(request, value);
            }
            Err(error) => self
                .events
                .reject(request, "OperationError", &error.to_string()),
        }
        Ok(())
    }
}
