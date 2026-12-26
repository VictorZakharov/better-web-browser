//! Descriptor conversions that carry validation of their own.
use crate::protocol::bindings::{BufferType, LayoutEntry, SampleType, SamplerType};
use crate::protocol::pipelines::{CullMode, DepthStencil, Multisample, Primitive};
use std::num::NonZeroU64;
use wgpu_types as wgt;

pub(super) fn shader_stages(bits: u32) -> Result<wgt::ShaderStages, String> {
    let allowed =
        wgt::ShaderStages::VERTEX | wgt::ShaderStages::FRAGMENT | wgt::ShaderStages::COMPUTE;
    wgt::ShaderStages::from_bits(wgt::ShaderStagesBits([bits, 0]))
        .filter(|stages| allowed.contains(*stages))
        .ok_or_else(|| format!("invalid shader stage visibility {bits:#x}"))
}

pub(super) fn binding_type(entry: &LayoutEntry) -> Result<wgt::BindingType, String> {
    let members = usize::from(entry.buffer.is_some())
        + usize::from(entry.sampler.is_some())
        + usize::from(entry.texture.is_some())
        + usize::from(entry.storage_texture.is_some())
        + usize::from(entry.external_texture.is_some());
    if members != 1 {
        return Err(format!(
            "bind group layout entry {} must define exactly one resource, not {members}",
            entry.binding
        ));
    }
    if let Some(buffer) = &entry.buffer {
        return Ok(wgt::BindingType::Buffer {
            ty: buffer_binding_type(buffer.kind),
            has_dynamic_offset: buffer.has_dynamic_offset,
            min_binding_size: NonZeroU64::new(buffer.min_binding_size),
        });
    }
    if let Some(sampler) = &entry.sampler {
        return Ok(wgt::BindingType::Sampler(sampler_binding_type(
            sampler.kind,
        )));
    }
    if let Some(texture) = &entry.texture {
        return Ok(wgt::BindingType::Texture {
            sample_type: texture_sample_type(texture.sample_type),
            view_dimension: texture.view_dimension,
            multisampled: texture.multisampled,
        });
    }
    if let Some(texture) = &entry.storage_texture {
        return Ok(wgt::BindingType::StorageTexture {
            access: texture.access,
            format: texture.format,
            view_dimension: texture.view_dimension,
        });
    }
    Ok(wgt::BindingType::ExternalTexture)
}

fn buffer_binding_type(kind: BufferType) -> wgt::BufferBindingType {
    match kind {
        BufferType::Uniform => wgt::BufferBindingType::Uniform,
        BufferType::Storage => wgt::BufferBindingType::Storage { read_only: false },
        BufferType::ReadOnlyStorage => wgt::BufferBindingType::Storage { read_only: true },
    }
}

fn sampler_binding_type(kind: SamplerType) -> wgt::SamplerBindingType {
    match kind {
        SamplerType::Filtering => wgt::SamplerBindingType::Filtering,
        SamplerType::NonFiltering => wgt::SamplerBindingType::NonFiltering,
        SamplerType::Comparison => wgt::SamplerBindingType::Comparison,
    }
}

fn texture_sample_type(kind: SampleType) -> wgt::TextureSampleType {
    match kind {
        SampleType::Float => wgt::TextureSampleType::Float { filterable: true },
        SampleType::UnfilterableFloat => wgt::TextureSampleType::Float { filterable: false },
        SampleType::Depth => wgt::TextureSampleType::Depth,
        SampleType::Sint => wgt::TextureSampleType::Sint,
        SampleType::Uint => wgt::TextureSampleType::Uint,
    }
}

pub(super) fn primitive(state: &Primitive) -> wgt::PrimitiveState {
    wgt::PrimitiveState {
        topology: state.topology,
        strip_index_format: state.strip_index_format,
        front_face: state.front_face,
        cull_mode: match state.cull_mode {
            CullMode::None => None,
            CullMode::Front => Some(wgt::Face::Front),
            CullMode::Back => Some(wgt::Face::Back),
        },
        unclipped_depth: state.unclipped_depth,
        polygon_mode: wgt::PolygonMode::Fill,
        conservative: false,
    }
}

pub(super) fn depth_stencil(state: &DepthStencil) -> wgt::DepthStencilState {
    wgt::DepthStencilState {
        format: state.format,
        depth_write_enabled: state.depth_write_enabled,
        depth_compare: state.depth_compare,
        stencil: wgt::StencilState {
            front: state.stencil_front,
            back: state.stencil_back,
            read_mask: state.stencil_read_mask,
            write_mask: state.stencil_write_mask,
        },
        bias: wgt::DepthBiasState {
            constant: state.depth_bias,
            slope_scale: state.depth_bias_slope_scale,
            clamp: state.depth_bias_clamp,
        },
    }
}

pub(super) fn multisample(state: &Multisample) -> wgt::MultisampleState {
    wgt::MultisampleState {
        count: state.count,
        mask: u64::from(state.mask),
        alpha_to_coverage_enabled: state.alpha_to_coverage_enabled,
    }
}

pub(crate) fn extent(size: [u32; 3]) -> wgt::Extent3d {
    wgt::Extent3d {
        width: size[0],
        height: size[1],
        depth_or_array_layers: size[2],
    }
}

/// `"rgba"`-style component swizzles; anything else is a validation error.
pub(super) fn swizzle(value: &str) -> Result<wgt::TextureComponentSwizzle, String> {
    let component = |byte| {
        Some(match byte {
            b'r' => wgt::ComponentSwizzle::R,
            b'g' => wgt::ComponentSwizzle::G,
            b'b' => wgt::ComponentSwizzle::B,
            b'a' => wgt::ComponentSwizzle::A,
            b'0' => wgt::ComponentSwizzle::Zero,
            b'1' => wgt::ComponentSwizzle::One,
            _ => return None,
        })
    };
    if value.is_empty() {
        return Ok(Default::default());
    }
    if let [r, g, b, a] = value.as_bytes()
        && let (Some(r), Some(g), Some(b), Some(a)) =
            (component(*r), component(*g), component(*b), component(*a))
    {
        return Ok(wgt::TextureComponentSwizzle { r, g, b, a });
    }
    Err(format!("invalid texture component swizzle \"{value}\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_entries_need_exactly_one_resource() {
        let entry = |json: &str| serde_json::from_str::<LayoutEntry>(json).unwrap();
        assert!(binding_type(&entry(r#"{"binding":0,"visibility":1}"#)).is_err());
        assert!(
            binding_type(&entry(
                r#"{"binding":0,"visibility":1,"sampler":{"type":"filtering"},"externalTexture":{}}"#
            ))
            .is_err()
        );
        assert_eq!(
            binding_type(&entry(
                r#"{"binding":0,"visibility":1,"buffer":{"type":"read-only-storage"}}"#
            )),
            Ok(wgt::BindingType::Buffer {
                ty: wgt::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            })
        );
        assert!(shader_stages(8).is_err());
    }

    #[test]
    fn swizzles_accept_only_four_known_components() {
        assert_eq!(swizzle("rgba"), Ok(Default::default()));
        assert_eq!(swizzle("b0r1").unwrap().g, wgt::ComponentSwizzle::Zero);
        for invalid in ["rgb", "rgbaa", "xyzw"] {
            assert!(swizzle(invalid).is_err());
        }
    }
}
