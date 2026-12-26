//! Limits exposed to pages, bucketed so exact hardware values never leak.
use serde_json::{Map, Value};
use wgpu_types as wgt;

/// `GPUSupportedLimits` members, in specification order.
const LIMITS: &[&str] = &[
    "maxTextureDimension1D",
    "maxTextureDimension2D",
    "maxTextureDimension3D",
    "maxTextureArrayLayers",
    "maxBindGroups",
    "maxBindGroupsPlusVertexBuffers",
    "maxImmediateSize",
    "maxBindingsPerBindGroup",
    "maxDynamicUniformBuffersPerPipelineLayout",
    "maxDynamicStorageBuffersPerPipelineLayout",
    "maxSampledTexturesPerShaderStage",
    "maxSamplersPerShaderStage",
    "maxStorageBuffersPerShaderStage",
    "maxStorageBuffersInVertexStage",
    "maxStorageBuffersInFragmentStage",
    "maxStorageTexturesPerShaderStage",
    "maxStorageTexturesInVertexStage",
    "maxStorageTexturesInFragmentStage",
    "maxUniformBuffersPerShaderStage",
    "maxUniformBufferBindingSize",
    "maxStorageBufferBindingSize",
    "minUniformBufferOffsetAlignment",
    "minStorageBufferOffsetAlignment",
    "maxVertexBuffers",
    "maxBufferSize",
    "maxVertexAttributes",
    "maxVertexBufferArrayStride",
    "maxInterStageShaderVariables",
    "maxColorAttachments",
    "maxColorAttachmentBytesPerSample",
    "maxComputeWorkgroupStorageSize",
    "maxComputeInvocationsPerWorkgroup",
    "maxComputeWorkgroupSizeX",
    "maxComputeWorkgroupSizeY",
    "maxComputeWorkgroupSizeZ",
    "maxComputeWorkgroupsPerDimension",
];

/// `maxImmediateSize` every WebGPU device offers.
const IMMEDIATE_BYTES: u32 = 64;
/// Descriptors all live bind groups of a device share. wgpu-hal reserves the
/// heap when it creates the device; its default of one million descriptors
/// adds about 23 MiB to every device.
const DESCRIPTORS: u32 = 1 << 18;

/// What a device created without `requiredLimits` supports.
fn defaults() -> wgt::Limits {
    wgt::Limits {
        max_immediate_size: IMMEDIATE_BYTES,
        max_non_sampler_bindings: DESCRIPTORS,
        ..wgt::Limits::defaults()
    }
}

/// Values shared by current discrete, integrated and software Direct3D 12
/// feature level 12 adapters.
fn modern() -> wgt::Limits {
    wgt::Limits {
        max_bind_groups: 8,
        max_buffer_size: 1 << 30,
        max_color_attachment_bytes_per_sample: 128,
        max_compute_invocations_per_workgroup: 1024,
        max_compute_workgroup_size_x: 1024,
        max_compute_workgroup_size_y: 1024,
        max_compute_workgroup_storage_size: 32 << 10,
        max_inter_stage_shader_variables: 28,
        max_sampled_textures_per_shader_stage: 48,
        max_storage_buffer_binding_size: 1 << 30,
        max_storage_buffers_per_shader_stage: 16,
        max_storage_buffers_in_vertex_stage: 16,
        max_storage_buffers_in_fragment_stage: 16,
        max_storage_textures_per_shader_stage: 8,
        max_storage_textures_in_vertex_stage: 8,
        max_storage_textures_in_fragment_stage: 8,
        max_texture_array_layers: 2048,
        max_texture_dimension_1d: 16384,
        max_texture_dimension_2d: 16384,
        max_vertex_attributes: 30,
        ..defaults()
    }
}

/// The highest bucket an adapter satisfies. Older hardware reports the WebGPU
/// defaults, which wgpu-core has already required of it.
pub(super) fn bucket(adapter: &wgt::Limits) -> wgt::Limits {
    let (adapter, modern) = (values(adapter), modern());
    let satisfied = values(&modern).iter().all(|(name, value)| {
        let (wanted, offered) = (value.as_u64(), adapter.get(name).and_then(Value::as_u64));
        if name.starts_with("min") {
            offered <= wanted
        } else {
            offered >= wanted
        }
    });
    if satisfied { modern } else { defaults() }
}

pub(super) fn values(limits: &wgt::Limits) -> Map<String, Value> {
    let Ok(Value::Object(mut all)) = serde_json::to_value(limits) else {
        return Map::new();
    };
    // Larger single buffers than the whole budget could never be allocated.
    let budget = breeze_platform::renderer_budget::current().webgpu_bytes() as u64;
    for name in ["maxBufferSize", "maxStorageBufferBindingSize"] {
        if let Some(value) = all.get_mut(name)
            && value.as_u64().is_some_and(|value| value > budget)
        {
            *value = budget.into();
        }
    }
    LIMITS
        .iter()
        .filter_map(|name| Some(((*name).to_owned(), all.remove(*name)?)))
        .collect()
}

/// Combine requested limits with the defaults a new device starts from.
/// <https://gpuweb.github.io/gpuweb/#dom-gpuadapter-requestdevice>
pub(super) fn required(
    supported: &wgt::Limits,
    requested: &Map<String, Value>,
) -> Result<wgt::Limits, String> {
    let supported = values(supported);
    let defaults = serde_json::to_value(defaults()).map_err(|e| e.to_string())?;
    let Value::Object(mut result) = defaults else {
        return Err("limits are not an object".into());
    };
    for (name, value) in requested {
        let supported = supported
            .get(name)
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("\"{name}\" is not a supported limit"))?;
        let value = value
            .as_u64()
            .ok_or_else(|| format!("invalid value for limit \"{name}\""))?;
        let default = result.get(name).and_then(Value::as_u64).unwrap_or(0);
        let value = admitted_limit(name, value, supported, default)?;
        result.insert(name.clone(), value.into());
    }
    serde_json::from_value(Value::Object(result)).map_err(|error| error.to_string())
}

/// The value to ask for: never worse than the default. Alignments are better when lower.
fn admitted_limit(name: &str, value: u64, supported: u64, default: u64) -> Result<u64, String> {
    if name.starts_with("min") {
        if value < supported || !value.is_power_of_two() || value > 1 << 31 {
            return Err(format!(
                "limit \"{name}\" requires a power of two of at least {supported}, not {value}"
            ));
        }
        return Ok(value.min(default));
    }
    if value > supported {
        return Err(format!(
            "limit \"{name}\" is {supported} on this adapter, below the required {value}"
        ));
    }
    Ok(value.max(default))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn request(value: Value) -> Result<wgt::Limits, String> {
        let Value::Object(value) = value else {
            unreachable!()
        };
        required(&defaults(), &value)
    }

    #[test]
    fn every_specified_limit_has_a_native_value() {
        let values = values(&defaults());
        let missing: Vec<_> = LIMITS
            .iter()
            .filter(|name| !values.contains_key(**name))
            .collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    fn requested_limits_never_go_below_defaults_or_above_support() {
        assert_eq!(
            request(json!({"maxBindGroups": 1}))
                .unwrap()
                .max_bind_groups,
            wgt::Limits::defaults().max_bind_groups
        );
        assert!(request(json!({"maxBindGroups": 100})).is_err());
        assert!(request(json!({"unknownLimit": 1})).is_err());
        assert!(request(json!({"minUniformBufferOffsetAlignment": 300})).is_err());
        assert!(request(json!({"minUniformBufferOffsetAlignment": 128})).is_err());
        assert_eq!(
            request(json!({"minUniformBufferOffsetAlignment": 512}))
                .unwrap()
                .min_uniform_buffer_offset_alignment,
            256
        );
    }

    #[test]
    fn adapters_only_report_whole_buckets() {
        let mut adapter = modern();
        adapter.max_texture_dimension_2d *= 2;
        adapter.max_vertex_buffers = 16;
        assert_eq!(bucket(&adapter), modern());
        adapter.max_bind_groups = 7;
        assert_eq!(bucket(&adapter), defaults());
    }
}
