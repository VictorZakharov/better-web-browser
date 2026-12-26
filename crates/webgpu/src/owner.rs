//! The single thread that owns one realm's devices and native objects.
//!
//! WebGPU's device timeline maps onto this thread: messages run in posting
//! order, wgpu-core's thread-local error scopes see exactly one realm, and
//! dropping the thread's tables ends every device it created.
use crate::backend;
use crate::events::Events;
use crate::host::Backlog;
use crate::presentation::{Canvas, Frames, SnapshotRequest};
use crate::protocol::{Id, Message};
use objects::{Object, Objects};
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use wgpu_core::instance::Instance;
use wgpu_core::pipeline::{ComputePipeline, CreatePipelineError, RenderPipeline};

mod adapters;
mod buffers;
mod compile;
pub(crate) mod convert;
pub(crate) mod device;
mod fxc;
mod groups;
mod limits;
pub(crate) mod objects;
mod pipelines;
mod queue;
pub(crate) mod rules;
mod textures;

pub(crate) enum Compiled {
    Compute(Result<Arc<ComputePipeline>, CreatePipelineError>),
    Render(Result<Arc<RenderPipeline>, CreatePipelineError>),
    Panicked,
}

pub(crate) enum Work {
    /// Operations as the bindings wrote them, in order.
    Batch(Vec<(String, Vec<u8>)>),
    Message(Message, Vec<u8>),
    /// The device's shared fence passed the value it was armed with.
    Wake(Id),
    Compiled {
        device: Id,
        id: Id,
        request: u64,
        result: Compiled,
    },
    /// A presentation fence of this canvas completed.
    FrameReady(Id),
    /// The realm still waits for a free compositor slot.
    RetryFrame(Id),
    Snapshot(SnapshotRequest),
    Stop,
}

/// Why a message could not run. API misuse never produces this: wgpu-core
/// reports it to error scopes and hands out invalid objects instead.
pub(crate) type Handled = Result<(), String>;

pub(crate) struct Owner {
    instance: Option<Arc<Instance>>,
    pub(crate) events: Events,
    pub(crate) frames: Frames,
    backlog: Arc<Backlog>,
    pub(crate) objects: Objects,
    pub(crate) canvases: HashMap<Id, Canvas>,
    compiler: compile::Compiler,
    waiter: device::Waiter,
    copy_waiter: device::Waiter,
    /// A panic inside the graphics stack leaves unknown native state behind.
    poisoned: bool,
}

impl Owner {
    pub(crate) fn new(
        events: Events,
        frames: Frames,
        sender: Sender<Work>,
        backlog: Arc<Backlog>,
    ) -> Self {
        Self {
            instance: None,
            compiler: compile::Compiler::new(sender.clone()),
            waiter: device::Waiter::new(sender.clone()),
            copy_waiter: device::Waiter::new(sender),
            events,
            frames,
            backlog,
            objects: Objects::default(),
            canvases: HashMap::new(),
            poisoned: false,
        }
    }

    pub(crate) fn run(&mut self, receiver: Receiver<Work>) {
        while let Ok(work) = receiver.recv() {
            match work {
                Work::Stop => break,
                Work::Batch(batch) => {
                    for (json, bytes) in batch {
                        let consumed = bytes.len();
                        match serde_json::from_str(&json) {
                            Ok(message) => self.perform(Work::Message(message, bytes)),
                            Err(error) => self
                                .events
                                .protocol(&format!("rejected WebGPU message: {error}")),
                        }
                        if consumed != 0 {
                            self.backlog.consume(consumed);
                        }
                    }
                }
                work => self.perform(work),
            }
        }
        self.backlog.close();
        // Unwinding out of driver teardown must not abort the renderer.
        let _ = catch_unwind(AssertUnwindSafe(|| {
            self.canvases.clear();
            self.objects.clear();
        }));
    }

    fn perform(&mut self, work: Work) {
        if self.poisoned {
            self.refuse(work);
        } else if catch_unwind(AssertUnwindSafe(|| self.handle(work))).is_err() {
            self.poison();
        }
    }

    fn handle(&mut self, work: Work) {
        match work {
            Work::Message(message, bytes) => {
                if let Err(error) = self.message(message, bytes) {
                    self.events.protocol(&error);
                }
            }
            Work::Wake(id) => {
                if let Ok(device) = self.objects.device(id) {
                    device.woken();
                    self.poll(&device);
                }
            }
            Work::Compiled {
                device,
                id,
                request,
                result,
            } => self.compiled(device, id, request, result),
            Work::FrameReady(id) => self.frame_ready(id),
            Work::RetryFrame(id) => self.publish_frame(id),
            Work::Snapshot(request) => {
                let snapshot = self.snapshot(request.canvas);
                let _ = request.reply.send(snapshot);
            }
            Work::Batch(_) | Work::Stop => {}
        }
    }

    fn poison(&mut self) {
        self.poisoned = true;
        for device in self.objects.devices() {
            device.report_lost("The graphics driver stack failed unexpectedly");
        }
        self.frames.clear();
        // The tables may hold locks poisoned mid-operation. Leaking them is
        // bounded by this realm; running their destructors is not safe.
        std::mem::forget(std::mem::take(&mut self.objects));
        std::mem::forget(std::mem::take(&mut self.canvases));
    }

    /// Promises must still settle after a poisoned owner loses its devices.
    fn refuse(&self, work: Work) {
        match work {
            Work::Message(message, _) => match message {
                Message::RequestAdapter { request, .. }
                | Message::PopErrorScope { request, .. } => {
                    self.events.resolve(request, serde_json::Value::Null)
                }
                Message::RequestDevice { request, .. }
                | Message::MapBuffer { request, .. }
                | Message::CompilationInfo { request, .. } => {
                    self.events
                        .reject(request, "OperationError", "The GPU device is lost")
                }
                Message::WorkDone { request, .. } => {
                    self.events.resolve(request, serde_json::Value::Null)
                }
                Message::CreateComputePipeline(pipeline) => self.refuse_pipeline(pipeline.request),
                Message::CreateRenderPipeline(pipeline) => self.refuse_pipeline(pipeline.request),
                _ => {}
            },
            Work::Snapshot(request) => {
                let _ = request.reply.send(None);
            }
            Work::Compiled { request, .. } => self.refuse_pipeline(Some(request)),
            Work::Wake(_)
            | Work::FrameReady(_)
            | Work::RetryFrame(_)
            | Work::Batch(_)
            | Work::Stop => {}
        }
    }

    fn refuse_pipeline(&self, request: Option<u64>) {
        if let Some(request) = request {
            self.events.reject(
                request,
                "GPUPipelineError:internal",
                "The GPU device is lost",
            );
        }
    }

    fn release(&mut self, ids: Vec<Id>) -> Handled {
        for id in ids {
            if let Some(Object::Device(device)) = self.objects.remove(id) {
                device.released();
            }
            if let Some(canvas) = self.canvases.remove(&id) {
                self.frames.remove(id);
                drop(canvas);
            }
        }
        crate::ledger::sweep();
        Ok(())
    }

    fn encode_commands(
        &mut self,
        (device, id): (Id, Id),
        label: &str,
        finish_label: &str,
        strings: &[String],
        bytes: &[u8],
    ) -> Handled {
        let device = self.objects.device(device)?;
        let commands =
            crate::commands::encode(&self.objects, &device, label, finish_label, strings, bytes)?;
        self.objects.insert(id, Object::CommandBuffer(commands));
        Ok(())
    }

    fn encode_bundle(
        &mut self,
        (device, id): (Id, Id),
        layout: &crate::protocol::passes::BundleLayout,
        finish_label: &str,
        strings: &[String],
        bytes: &[u8],
    ) -> Handled {
        let device = self.objects.device(device)?;
        let (bundle, info) = crate::commands::encode_bundle(
            &self.objects,
            &device,
            layout,
            finish_label,
            strings,
            bytes,
        )?;
        self.objects.insert(id, Object::Bundle(bundle, info));
        Ok(())
    }

    // Flat match: one arm per message.
    fn message(&mut self, message: Message, bytes: Vec<u8>) -> Handled {
        match message {
            Message::RequestAdapter {
                id,
                request,
                power_preference,
                force_fallback_adapter,
            } => self.request_adapter(id, request, &power_preference, force_fallback_adapter),
            Message::RequestDevice {
                adapter,
                id,
                request,
                label,
                features,
                limits,
            } => self.request_device(adapter, id, request, &label, &features, &limits),
            Message::DestroyDevice { device } => self.destroy_device(device),
            Message::PushErrorScope { device, filter } => {
                self.objects.device(device)?.push_scope(filter);
                Ok(())
            }
            Message::PopErrorScope { device, request } => self.pop_scope(device, request),
            Message::ReportError { device, message } => {
                self.objects.device(device)?.validation_error(message);
                Ok(())
            }

            Message::CreateBuffer {
                device,
                id,
                label,
                size,
                usage,
                mapped,
            } => self.create_buffer(device, id, &label, size, usage, mapped),
            Message::MapBuffer {
                device,
                buffer,
                request,
                mode,
                offset,
                size,
            } => self.map_buffer(device, buffer, request, mode, offset, size),
            Message::WriteMapped { buffer, ranges } => self.write_mapped(buffer, &ranges, &bytes),
            Message::UnmapBuffer { buffer } => {
                self.objects.buffer(buffer)?.unmap();
                Ok(())
            }
            Message::Destroy { id } => self.destroy(id),
            Message::Release { ids } => self.release(ids),

            Message::CreateTexture(desc) => self.create_texture(&desc),
            Message::CreateView(desc) => self.create_view(&desc),
            Message::CreateSampler(desc) => self.create_sampler(&desc),
            Message::ImportExternalTexture(desc) => self.import_external_texture(&desc, &bytes),
            Message::CreateQuerySet {
                device,
                id,
                label,
                kind,
                count,
            } => self.create_query_set(device, id, &label, &kind, count),

            Message::CreateBindGroupLayout(desc) => self.create_bind_group_layout(&desc),
            Message::CreatePipelineLayout(desc) => self.create_pipeline_layout(&desc),
            Message::CreateBindGroup(desc) => self.create_bind_group(&desc),
            Message::CreateShaderModule {
                device,
                id,
                label,
                code,
            } => self.create_shader_module(device, id, &label, code),
            Message::CompilationInfo { module, request } => self.compilation_info(module, request),
            Message::CreateComputePipeline(desc) => self.create_compute_pipeline(desc),
            Message::CreateRenderPipeline(desc) => self.create_render_pipeline(*desc),
            Message::PipelineLayoutOf {
                pipeline,
                id,
                index,
            } => self.pipeline_layout_of(pipeline, id, index),

            Message::EncodeCommands {
                device,
                id,
                label,
                finish_label,
                strings,
            } => self.encode_commands((device, id), &label, &finish_label, &strings, &bytes),
            Message::EncodeBundle {
                device,
                id,
                layout,
                finish_label,
                strings,
            } => self.encode_bundle((device, id), &layout, &finish_label, &strings, &bytes),

            Message::Submit { device, buffers } => self.submit(device, &buffers),
            Message::WorkDone { device, request } => self.work_done(device, request),
            Message::WriteBuffer {
                device,
                buffer,
                offset,
            } => self.write_buffer(device, buffer, offset, &bytes),
            Message::WriteTexture {
                device,
                destination,
                layout,
                size,
            } => self.write_texture(device, &destination, layout, size, &bytes),
            Message::CopyExternalImage(desc) => self.copy_external_image(&desc, &bytes),

            Message::ConfigureCanvas(desc) => self.configure_canvas(desc),
            Message::UnconfigureCanvas { canvas } => {
                self.canvases.remove(&canvas);
                self.frames.remove(canvas);
                Ok(())
            }
            Message::CurrentTexture { canvas, id } => self.current_texture(canvas, id),
            Message::PresentCanvas { canvas } => self.present_canvas(canvas),
        }
    }

    pub(crate) fn instance(&mut self) -> &Arc<Instance> {
        self.instance.get_or_insert_with(backend::instance)
    }

    /// Run completed callbacks, then arm the fence again if work remains.
    pub(crate) fn poll(&self, device: &Rc<device::Device>) {
        device.poll(&self.events);
        device.arm(&self.waiter);
    }
}

#[cfg(test)]
mod tests;
