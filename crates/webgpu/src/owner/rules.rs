//! WebGPU rules that wgpu-core does not enforce, and the invalid objects that
//! breaking them must produce.
use super::device::Device;
use crate::protocol::pipelines;
use serde_json::{Value, json};
use std::borrow::Cow;
use std::sync::Arc;
use wgpu_core::command::CommandBuffer;
use wgpu_core::naga::diagnostic_filter::FilterableTriggeringRule;
use wgpu_core::naga::{Binding, BuiltIn, Module, Type, TypeInner, UniqueArena, front::wgsl};
use wgpu_core::pipeline::{
    ComputePipeline, ComputePipelineDescriptor, ProgrammableStageDescriptor, RenderPipeline,
    RenderPipelineVertexProcessor, ResolvedGeneralRenderPipelineDescriptor, ShaderModuleDescriptor,
    ShaderModuleSource, VertexState,
};
use wgpu_types as wgt;

/// <https://gpuweb.github.io/gpuweb/#abstract-opdef-validating-gpumultisamplestate>
pub(super) fn alpha_to_coverage(
    desc: &pipelines::Render,
    features: wgt::Features,
    code: &str,
) -> Result<(), String> {
    if !desc.multisample.alpha_to_coverage_enabled {
        return Ok(());
    }
    if desc.multisample.count < 2 {
        return Err("alpha-to-coverage needs a multisampled pipeline".into());
    }
    let target = desc
        .fragment
        .as_ref()
        .and_then(|fragment| fragment.targets.first()?.as_ref())
        .ok_or("alpha-to-coverage needs a first color target")?;
    let blendable = matches!(
        target.format.sample_type(None, None),
        Some(wgt::TextureSampleType::Float { filterable: true })
    ) || target.format == wgt::TextureFormat::Rgba32Float
        && features.contains(wgt::Features::FLOAT32_BLENDABLE);
    if target.format.components() != 4 || !blendable {
        return Err(format!(
            "alpha-to-coverage needs a blendable first target with alpha, not {:?}",
            target.format
        ));
    }
    let entry = desc
        .fragment
        .as_ref()
        .and_then(|fragment| fragment.stage.entry_point.as_deref());
    if wgsl::parse_str(code).is_ok_and(|module| writes_sample_mask(&module, entry)) {
        return Err("alpha-to-coverage excludes a sample_mask output".into());
    }
    Ok(())
}

/// Warnings for `diagnostic(..)` filters whose rule name is not a WGSL rule.
///
/// Naga only logs them. <https://www.w3.org/TR/WGSL/#diagnostics>
pub(super) fn unknown_diagnostic_rules(code: &str) -> Vec<Value> {
    let Ok(module) = wgsl::parse_str(code) else {
        return Vec::new();
    };
    module
        .diagnostic_filters
        .iter()
        .filter_map(|(handle, filter)| {
            let FilterableTriggeringRule::Unknown(rule) = &filter.inner.triggering_rule else {
                return None;
            };
            let at = module.diagnostic_filters.get_span(handle);
            let at = at.location(code);
            let at = wgt::SourceLocation {
                line_number: at.line_number,
                line_position: at.line_position,
                offset: at.offset,
                length: at.length,
            }
            .to_utf16(code);
            Some(json!({
                "message": format!("unknown diagnostic rule `{rule}`"),
                "type": "warning",
                "lineNum": at.line_number,
                "linePos": at.line_position,
                "offset": at.offset,
                "length": at.length,
            }))
        })
        .collect()
}

fn writes_sample_mask(module: &Module, entry: Option<&str>) -> bool {
    let is_mask =
        |binding: &Option<Binding>| matches!(binding, Some(Binding::BuiltIn(BuiltIn::SampleMask)));
    let member = |types: &UniqueArena<Type>, ty| match &types[ty].inner {
        TypeInner::Struct { members, .. } => members.iter().any(|member| is_mask(&member.binding)),
        _ => false,
    };
    module
        .entry_points
        .iter()
        .filter(|point| point.stage == wgpu_core::naga::ShaderStage::Fragment)
        .filter(|point| entry.is_none_or(|entry| point.name == entry))
        .filter_map(|point| point.function.result.as_ref())
        .any(|result| is_mask(&result.binding) || member(&module.types, result.ty))
}

fn broken_stage(device: &Device) -> ProgrammableStageDescriptor<'static> {
    ProgrammableStageDescriptor {
        module: device.native.create_shader_module(
            &ShaderModuleDescriptor {
                label: None,
                runtime_checks: wgt::ShaderRuntimeChecks::checked(),
            },
            ShaderModuleSource::Wgsl(Cow::Borrowed("invalid")),
        ),
        entry_point: None,
        constants: Default::default(),
        zero_initialize_workgroup_memory: true,
    }
}

/// Every use of the result reports a validation error, as WebGPU's invalid
/// objects do. Creating one reports nothing.
pub(super) fn invalid_render_pipeline(device: &Device) -> Arc<RenderPipeline> {
    device.silently(|| {
        device
            .native
            .create_render_pipeline(ResolvedGeneralRenderPipelineDescriptor {
                label: None,
                layout: None,
                vertex: RenderPipelineVertexProcessor::Vertex(VertexState {
                    stage: broken_stage(device),
                    buffers: Cow::Borrowed(&[]),
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: None,
                multiview_mask: None,
                cache: None,
            })
    })
}

pub(super) fn invalid_compute_pipeline(device: &Device) -> Arc<ComputePipeline> {
    device.silently(|| {
        device
            .native
            .create_compute_pipeline(ComputePipelineDescriptor {
                label: None,
                layout: None,
                stage: broken_stage(device),
                cache: None,
            })
    })
}

pub(crate) fn invalid_commands(device: &Device) -> Arc<CommandBuffer> {
    device.silently(|| {
        let encoder = device.native.create_command_encoder(&Default::default());
        encoder.pop_debug_group();
        encoder.finish(&Default::default())
    })
}
