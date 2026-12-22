//! Shader modules and pipelines, synchronous and asynchronous.
use super::convert;
use super::objects::Object;
use super::{Compiled, Handled, Owner};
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
            ShaderModuleSource::Wgsl(Cow::Borrowed(&code)),
        );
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
        let buffers: Vec<_> = desc
            .vertex
            .buffers
            .into_iter()
            .map(|buffer| {
                buffer.map(|buffer| VertexBufferLayout {
                    array_stride: buffer.array_stride,
                    step_mode: buffer.step_mode,
                    attributes: buffer.attributes.into(),
                })
            })
            .collect();
        let fragment = match desc.fragment {
            None => None,
            Some(fragment) => {
                let mut targets = Vec::with_capacity(fragment.targets.len());
                for target in fragment.targets {
                    targets.push(target.map(|target| wgt::ColorTargetState {
                        format: target.format,
                        blend: target.blend,
                        write_mask: wgt::ColorWrites::from_bits_retain(target.write_mask),
                    }));
                }
                Some(FragmentState {
                    stage: self.stage(fragment.stage)?,
                    targets: targets.into(),
                })
            }
        };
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
        match desc.request {
            None => {
                let pipeline = device.native.create_render_pipeline(native);
                self.objects
                    .insert(desc.id, Object::RenderPipeline(pipeline));
            }
            Some(request) => {
                let device = device.native.clone();
                self.compiler.submit(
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

    pub(super) fn compiled(&mut self, id: Id, request: u64, result: Compiled) {
        let object = match result {
            Compiled::Compute(Ok(pipeline)) => Object::ComputePipeline(pipeline),
            Compiled::Render(Ok(pipeline)) => Object::RenderPipeline(pipeline),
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
