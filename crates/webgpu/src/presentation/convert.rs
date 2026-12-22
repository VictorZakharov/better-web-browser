//! Private render passes that normalize canvas images to 8-bit sRGB.
use crate::owner::device::Device;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use wgpu_core::binding_model::{BindGroupDescriptor, BindGroupEntry, BindingResource};
use wgpu_core::command::{
    CommandEncoder, LoadOp, RenderPassColorAttachment, ResolvedRenderPassDescriptor, StoreOp,
};
use wgpu_core::pipeline::{
    FragmentState, ProgrammableStageDescriptor, RenderPipeline, RenderPipelineVertexProcessor,
    ResolvedGeneralRenderPipelineDescriptor, ShaderModule, ShaderModuleDescriptor,
    ShaderModuleSource, VertexState,
};
use wgpu_core::resource::{Texture, TextureView};
use wgpu_types as wgt;

const SHADER: &str = r#"
@group(0) @binding(0) var source: texture_2d<f32>;
override opaque: bool = false;
override display_p3: bool = false;

@vertex fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
}

fn decode(value: vec3f) -> vec3f {
    return select(pow((value + 0.055) / 1.055, vec3f(2.4)), value / 12.92, value <= vec3f(0.04045));
}
fn encode(value: vec3f) -> vec3f {
    return select(1.055 * pow(value, vec3f(1.0 / 2.4)) - 0.055, value * 12.92, value <= vec3f(0.0031308));
}

@fragment fn fragment(@builtin(position) position: vec4f) -> @location(0) vec4f {
    var color = textureLoad(source, vec2i(position.xy), 0);
    if opaque { color.a = 1.0; }
    color.a = clamp(color.a, 0.0, 1.0);
    if display_p3 && color.a > 0.0 {
        // CSS Color 4 linear Display P3 to linear sRGB. Colors outside sRGB
        // clip, because the compositor surface is 8-bit sRGB.
        let to_srgb = mat3x3f(
            1.2249401763, -0.0420569547, -0.0196375546,
            -0.2249401763, 1.0420569547, -0.0786360456,
            0.0, 0.0, 1.0982736001);
        let linear = to_srgb * decode(clamp(color.rgb / color.a, vec3f(0.0), vec3f(1.0)));
        color = vec4f(encode(clamp(linear, vec3f(0.0), vec3f(1.0))) * color.a, color.a);
    }
    // Premultiplied components above alpha are not a color; clamp them.
    return vec4f(clamp(color.rgb, vec3f(0.0), vec3f(color.a)), color.a);
}
"#;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Conversion {
    pub(super) target: wgt::TextureFormat,
    pub(super) opaque: bool,
    pub(super) display_p3: bool,
}

/// Conversion pipelines of one device, compiled on first use.
#[derive(Default)]
pub(crate) struct Converter {
    module: RefCell<Option<Arc<ShaderModule>>>,
    pipelines: RefCell<HashMap<Conversion, Arc<RenderPipeline>>>,
}

impl Converter {
    fn pipeline(&self, device: &Device, conversion: Conversion) -> Arc<RenderPipeline> {
        if let Some(pipeline) = self.pipelines.borrow().get(&conversion) {
            return pipeline.clone();
        }
        let module = self
            .module
            .borrow_mut()
            .get_or_insert_with(|| {
                device.native.create_shader_module(
                    &ShaderModuleDescriptor {
                        label: None,
                        runtime_checks: wgt::ShaderRuntimeChecks::checked(),
                    },
                    ShaderModuleSource::Wgsl(SHADER.into()),
                )
            })
            .clone();
        let stage = |name: &'static str, constants: &[(&str, bool)]| ProgrammableStageDescriptor {
            module: module.clone(),
            entry_point: Some(name.into()),
            constants: constants
                .iter()
                .map(|(name, value)| ((*name).to_owned(), f64::from(u8::from(*value))))
                .collect(),
            zero_initialize_workgroup_memory: true,
        };
        let pipeline =
            device
                .native
                .create_render_pipeline(ResolvedGeneralRenderPipelineDescriptor {
                    label: None,
                    layout: None,
                    vertex: RenderPipelineVertexProcessor::Vertex(VertexState {
                        stage: stage("vertex", &[]),
                        buffers: Default::default(),
                    }),
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    fragment: Some(FragmentState {
                        stage: stage(
                            "fragment",
                            &[
                                ("opaque", conversion.opaque),
                                ("display_p3", conversion.display_p3),
                            ],
                        ),
                        targets: vec![Some(wgt::ColorTargetState {
                            format: conversion.target,
                            blend: None,
                            write_mask: wgt::ColorWrites::ALL,
                        })]
                        .into(),
                    }),
                    multiview_mask: None,
                    cache: None,
                });
        self.pipelines
            .borrow_mut()
            .insert(conversion, pipeline.clone());
        pipeline
    }

    pub(super) fn draw(
        &self,
        device: &Device,
        encoder: &Arc<CommandEncoder>,
        source: &Arc<TextureView>,
        target: &Arc<TextureView>,
        conversion: Conversion,
    ) {
        let pipeline = self.pipeline(device, conversion);
        let group = device.native.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: pipeline.get_bind_group_layout(0),
            entries: vec![BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(source.clone()),
            }]
            .into(),
        });
        let mut pass = begin(encoder, target);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, Some(group), &[]);
        pass.draw(3, 1, 0, 0);
        pass.end();
    }
}

/// Start a pass whose single attachment begins transparent black.
pub(super) fn begin(
    encoder: &Arc<CommandEncoder>,
    target: &Arc<TextureView>,
) -> wgpu_core::command::RenderPass {
    encoder.begin_render_pass(ResolvedRenderPassDescriptor {
        label: None,
        color_attachments: vec![Some(RenderPassColorAttachment {
            view: target.clone(),
            depth_slice: None,
            resolve_target: None,
            load_op: LoadOp::Clear(wgt::Color::TRANSPARENT),
            store_op: StoreOp::Store,
        })]
        .into(),
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

/// Leave a texture that another tracker or API also uses in `COMMON` state.
pub(super) fn hand_over(encoder: &Arc<CommandEncoder>, texture: &Arc<Texture>) {
    encoder.transition_resources(
        std::iter::empty(),
        std::iter::once(wgt::TextureTransition {
            texture: texture.clone(),
            selector: None,
            state: wgt::TextureUses::PRESENT,
        }),
    );
}
