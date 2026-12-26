//! Shader modules and pipelines, synchronous and asynchronous.
use super::convert;
use super::device::Device;
use super::objects::Object;
use super::{Compiled, Handled, Owner, fxc, rules};
use crate::protocol::{Id, label, pipelines};
use serde_json::{Value, json};
use std::borrow::Cow;
use wgpu_core::pipeline::{
    ComputePipelineDescriptor, CreatePipelineError, FragmentState, ProgrammableStageDescriptor,
    RenderPipelineVertexProcessor, ResolvedGeneralRenderPipelineDescriptor, ShaderModuleDescriptor,
    ShaderModuleSource, VertexBufferLayout, VertexState,
};
use wgpu_types as wgt;
use wgpu_types::error::{ErrorType, WebGpuError};

fn rewrite_for_fxc(code: &str) -> Option<wgpu_core::naga::Module> {
    if crate::shader_compiler::loaded().is_some() {
        return None;
    }
    fxc::rewrite(code)
}

fn vertex_buffers(
    buffers: Vec<Option<pipelines::VertexBuffer>>,
) -> Vec<Option<VertexBufferLayout<'static>>> {
    buffers
        .into_iter()
        .map(|buffer| {
            buffer.map(|buffer| VertexBufferLayout {
                array_stride: buffer.array_stride,
                step_mode: buffer.step_mode,
                attributes: buffer.attributes.into(),
            })
        })
        .collect()
}

fn reads_stencil_reference(state: &wgt::DepthStencilState) -> bool {
    state.stencil.front.needs_ref_value() || state.stencil.back.needs_ref_value()
}

impl Owner {
    pub(super) fn create_shader_module(
        &mut self,
        device: Id,
        id: Id,
        name: &str,
        code: String,
    ) -> Handled {
        let device = self.objects.device(device)?;
        let module = device.native.create_shader_module(
            &ShaderModuleDescriptor {
                label: label(name),
                // Bounds checks and loop bounding are the sandbox between WGSL
                // and driver-compiled code; author input never disables them.
                runtime_checks: wgt::ShaderRuntimeChecks::checked(),
            },
            match rewrite_for_fxc(&code) {
                Some(module) => ShaderModuleSource::Naga(Cow::Owned(module)),
                None => ShaderModuleSource::Wgsl(Cow::Borrowed(&code)),
            },
        );
        // The validation error only says that parsing failed.
        for message in &module.compilation_info().messages {
            self.events.log(&message.message);
        }
        self.objects.insert(id, Object::ShaderModule(module, code));
        Ok(())
    }

    pub(super) fn compilation_info(&mut self, module: Id, request: u64) -> Handled {
        let Some(Object::ShaderModule(module, code)) = self.objects.get(module) else {
            return Err("compilation info of an unknown shader module".into());
        };
        let messages: Vec<Value> = module
            .compilation_info()
            .messages
            .iter()
            .map(|message| {
                // JavaScript source positions count UTF-16 code units.
                let location = message
                    .location
                    .as_ref()
                    .map(|location| location.to_utf16(code));
                json!({
                    "message": message.message,
                    "type": match message.message_type {
                        wgt::CompilationMessageType::Error => "error",
                        wgt::CompilationMessageType::Warning => "warning",
                        wgt::CompilationMessageType::Info => "info",
                    },
                    "lineNum": location.as_ref().map_or(0, |at| at.line_number),
                    "linePos": location.as_ref().map_or(0, |at| at.line_position),
                    "offset": location.as_ref().map_or(0, |at| at.offset),
                    "length": location.as_ref().map_or(0, |at| at.length),
                })
            })
            .chain(rules::unknown_diagnostic_rules(code))
            .collect();
        self.events.resolve(request, Value::Array(messages));
        Ok(())
    }

    fn stage(
        &self,
        stage: pipelines::Stage,
    ) -> Result<ProgrammableStageDescriptor<'static>, String> {
        Ok(ProgrammableStageDescriptor {
            module: self.objects.shader_module(stage.module)?,
            entry_point: stage.entry_point.map(Cow::Owned),
            constants: stage.constants.into_iter().collect(),
            zero_initialize_workgroup_memory: true,
        })
    }

    pub(super) fn create_compute_pipeline(&mut self, desc: pipelines::Compute) -> Handled {
        let device = self.objects.device(desc.device)?;
        let native = ComputePipelineDescriptor {
            label: (!desc.label.is_empty()).then_some(Cow::Owned(desc.label)),
            layout: desc
                .layout
                .map(|id| self.objects.pipeline_layout(id))
                .transpose()?,
            stage: self.stage(desc.compute)?,
            cache: None,
        };
        match desc.request {
            None => {
                let pipeline = device.native.create_compute_pipeline(native);
                self.objects
                    .insert(desc.id, Object::ComputePipeline(pipeline));
            }
            Some(request) => {
                let device = device.native.clone();
                self.compiler.submit(
                    desc.device,
                    desc.id,
                    request,
                    Box::new(move || {
                        Compiled::Compute(device.create_compute_pipeline_or_error(native))
                    }),
                );
            }
        }
        Ok(())
    }

    pub(super) fn create_render_pipeline(&mut self, desc: pipelines::Render) -> Handled {
        let device = self.objects.device(desc.device)?;
        if let Err(error) = self.check_alpha_to_coverage(&device, &desc) {
            self.refuse_render_pipeline(&device, desc.id, desc.request, error);
            return Ok(());
        }
        let buffers = vertex_buffers(desc.vertex.buffers);
        let fragment = desc
            .fragment
            .map(|fragment| self.fragment_state(fragment))
            .transpose()?;
        let native = ResolvedGeneralRenderPipelineDescriptor {
            label: (!desc.label.is_empty()).then_some(Cow::Owned(desc.label)),
            layout: desc
                .layout
                .map(|id| self.objects.pipeline_layout(id))
                .transpose()?,
            vertex: RenderPipelineVertexProcessor::Vertex(VertexState {
                stage: self.stage(desc.vertex.stage)?,
                buffers: buffers.into(),
            }),
            primitive: convert::primitive(&desc.primitive),
            depth_stencil: desc.depth_stencil.as_ref().map(convert::depth_stencil),
            multisample: convert::multisample(&desc.multisample),
            fragment,
            multiview_mask: None,
            cache: None,
        };
        if native
            .depth_stencil
            .as_ref()
            .is_some_and(reads_stencil_reference)
        {
            self.objects.note_stencil_reference(desc.id);
        }
        match desc.request {
            None => {
                let pipeline = device.native.create_render_pipeline(native);
                self.objects
                    .insert(desc.id, Object::RenderPipeline(pipeline));
            }
            Some(request) => {
                let device = device.native.clone();
                self.compiler.submit(
                    desc.device,
                    desc.id,
                    request,
                    Box::new(move || {
                        Compiled::Render(device.create_render_pipeline_or_error(native))
                    }),
                );
            }
        }
        Ok(())
    }

    fn check_alpha_to_coverage(
        &self,
        device: &Device,
        desc: &pipelines::Render,
    ) -> Result<(), String> {
        let fragment_code = desc.fragment.as_ref().map_or("", |fragment| {
            match self.objects.get(fragment.stage.module) {
                Some(Object::ShaderModule(_, code)) => code,
                _ => "",
            }
        });
        rules::alpha_to_coverage(desc, *device.native.features(), fragment_code)
    }

    /// Report a rule that wgpu-core does not check. Only a rejected promise leaves no object.
    fn refuse_render_pipeline(
        &mut self,
        device: &Device,
        id: Id,
        request: Option<u64>,
        error: String,
    ) {
        match request {
            Some(request) if !device.is_lost() => {
                self.events
                    .reject(request, "GPUPipelineError:validation", &error);
                return;
            }
            Some(request) => self.events.resolve(request, Value::Null),
            None => device.validation_error(error),
        }
        let pipeline = rules::invalid_render_pipeline(device);
        self.objects.insert(id, Object::RenderPipeline(pipeline));
    }

    fn fragment_state(
        &self,
        fragment: pipelines::Fragment,
    ) -> Result<FragmentState<'static>, String> {
        let mut targets = Vec::with_capacity(fragment.targets.len());
        for target in fragment.targets {
            targets.push(target.map(|target| wgt::ColorTargetState {
                format: target.format,
                blend: target.blend,
                write_mask: wgt::ColorWrites::from_bits_retain(target.write_mask),
            }));
        }
        Ok(FragmentState {
            stage: self.stage(fragment.stage)?,
            targets: targets.into(),
        })
    }

    pub(super) fn compiled(&mut self, device: Id, id: Id, request: u64, result: Compiled) {
        // A lost device reports no errors: creation succeeds with an invalid
        // pipeline. <https://gpuweb.github.io/gpuweb/#dom-gpudevice-createrenderpipelineasync>
        let lost = self.objects.device(device).ok();
        let lost = lost.filter(|device| device.is_lost());
        let object = match result {
            Compiled::Compute(Ok(pipeline)) => Object::ComputePipeline(pipeline),
            Compiled::Render(Ok(pipeline)) => Object::RenderPipeline(pipeline),
            Compiled::Compute(Err(_)) if let Some(device) = &lost => {
                Object::ComputePipeline(rules::invalid_compute_pipeline(device))
            }
            Compiled::Render(Err(_)) if let Some(device) = &lost => {
                Object::RenderPipeline(rules::invalid_render_pipeline(device))
            }
            Compiled::Compute(Err(error)) | Compiled::Render(Err(error)) => {
                self.reject_pipeline(request, &error);
                return;
            }
            Compiled::Panicked => {
                self.events.reject(
                    request,
                    "GPUPipelineError:internal",
                    "The shader compiler failed unexpectedly",
                );
                return;
            }
        };
        self.objects.insert(id, object);
        self.events.resolve(request, Value::Null);
    }

    /// <https://gpuweb.github.io/gpuweb/#gpupipelineerror>
    fn reject_pipeline(&self, request: u64, error: &CreatePipelineError) {
        let reason = match error.webgpu_error_type() {
            ErrorType::Validation => "GPUPipelineError:validation",
            _ => "GPUPipelineError:internal",
        };
        self.events
            .reject(request, reason, &wgpu_core::error::format_error(error));
    }

    pub(super) fn pipeline_layout_of(&mut self, pipeline: Id, id: Id, index: u32) -> Handled {
        let layout = match self.objects.get(pipeline) {
            Some(Object::ComputePipeline(pipeline)) => pipeline.get_bind_group_layout(index),
            Some(Object::RenderPipeline(pipeline)) => pipeline.get_bind_group_layout(index),
            _ => return Err(format!("WebGPU object {pipeline} is not a pipeline")),
        };
        self.objects.insert(id, Object::BindGroupLayout(layout));
        Ok(())
    }
}
