//! Adapter discovery and device admission.
use super::device::Device;
use super::objects::Object;
use super::{Handled, Owner, limits};
use crate::protocol::{Id, label};
use serde_json::{Map, Value, json};
use wgpu_core::instance::Adapter;
use wgpu_types as wgt;

/// Native capabilities that WebGPU treats as part of core, not as features.
fn implicit() -> wgt::Features {
    wgt::Features::CORE_FEATURES_AND_LIMITS
        | wgt::Features::IMMEDIATES
        | wgt::Features::EXTERNAL_TEXTURE
}

/// Features this implementation exposes when the adapter supports them.
///
/// `timestamp-query` stays hidden until results are quantized; unquantized GPU
/// timestamps are a high-resolution timer.
/// <https://gpuweb.github.io/gpuweb/#security-timing>
fn exposed() -> wgt::Features {
    wgt::Features::all_webgpu_mask() - wgt::Features::TIMESTAMP_QUERY - wgt::Features::IMMEDIATES
}

fn feature_names(features: wgt::Features) -> Vec<&'static str> {
    let mut names: Vec<_> = (features & exposed())
        .iter()
        .filter_map(|feature| feature.as_str())
        .collect();
    if !names.contains(&"core-features-and-limits") {
        names.insert(0, "core-features-and-limits");
    }
    names
}

fn vendor(id: u32) -> &'static str {
    // PCI-SIG vendor identities. A coarse name is all the API requires; the
    // marketing name and driver version would only add fingerprinting surface.
    match id {
        0x10de => "nvidia",
        0x1002 | 0x1022 => "amd",
        0x8086 => "intel",
        0x1414 => "microsoft",
        0x5143 | 0x4d4f_4351 => "qualcomm",
        _ => "",
    }
}

fn describe(adapter: &Adapter) -> Value {
    let info = adapter.get_info();
    json!({
        "features": feature_names(adapter.features()),
        "limits": limits::values(&limits::bucket(&adapter.limits())),
        "info": {
            "vendor": vendor(info.vendor),
            "architecture": "",
            "device": "",
            "description": "",
            "subgroupMinSize": info.subgroup_min_size.max(4),
            "subgroupMaxSize": info.subgroup_max_size.clamp(4, 128),
            "isFallbackAdapter": info.device_type == wgt::DeviceType::Cpu,
        },
    })
}

impl Owner {
    pub(super) fn request_adapter(
        &mut self,
        id: Id,
        request: u64,
        power: &str,
        fallback: bool,
    ) -> Handled {
        let power = match power {
            "low-power" => wgt::PowerPreference::LowPower,
            "high-performance" => wgt::PowerPreference::HighPerformance,
            _ => wgt::PowerPreference::None,
        };
        let instance = self.instance().clone();
        match crate::backend::adapter(&instance, power, fallback) {
            Some(adapter) => {
                let value = describe(&adapter);
                self.objects.insert(id, Object::Adapter(adapter));
                self.events.resolve(request, value);
            }
            None => self.events.resolve(request, Value::Null),
        }
        Ok(())
    }

    pub(super) fn request_device(
        &mut self,
        adapter: Id,
        id: Id,
        request: u64,
        name: &str,
        features: &[String],
        limits: &Map<String, Value>,
    ) -> Handled {
        let adapter = self.objects.adapter(adapter)?;
        let (required, limits) = match admitted_request(&adapter, features, limits) {
            Ok(admitted) => admitted,
            Err((name, message)) => {
                self.events.reject(request, name, &message);
                return Ok(());
            }
        };
        let created = adapter.request_device(&wgt::DeviceDescriptor {
            label: label(name),
            required_features: required,
            required_limits: limits,
            default_queue: Default::default(),
            experimental_features: Default::default(),
            // Default hints reserve hundreds of megabytes per heap block, most
            // of a standard renderer's Job limit.
            memory_hints: wgt::MemoryHints::MemoryUsage,
            trace: wgt::Trace::Off,
        });
        let (device, queue) = match created {
            Ok(created) => created,
            Err(error) => {
                self.events
                    .reject(request, "OperationError", &error.to_string());
                return Ok(());
            }
        };
        let value = json!({
            "features": feature_names(required),
            "limits": limits::values(device.limits()),
        });
        let software = adapter.get_info().device_type == wgt::DeviceType::Cpu;
        let device = Device::new(id, device, queue, &self.events, software)?;
        self.objects.insert(id, Object::Device(device));
        self.events.resolve(request, value);
        Ok(())
    }
}

/// The features and limits to open a device with, or the exception that refuses them.
fn admitted_request(
    adapter: &Adapter,
    features: &[String],
    limits: &Map<String, Value>,
) -> Result<(wgt::Features, wgt::Limits), (&'static str, String)> {
    let available = adapter.features();
    let mut required = implicit() & available;
    for name in features {
        let feature = name
            .parse::<wgt::Features>()
            .ok()
            .filter(|feature| (available & exposed()).contains(*feature));
        match feature {
            Some(feature) => required |= feature,
            None if name == "core-features-and-limits" => {}
            None => {
                let message = format!("This adapter does not support the feature \"{name}\"");
                return Err(("TypeError", message));
            }
        }
    }
    let limits = limits::required(&limits::bucket(&adapter.limits()), limits)
        .map_err(|error| ("OperationError", error))?;
    if !crate::ledger::admits(super::device::DEVICE_BYTES) {
        let message = "Not enough memory for a GPU device".into();
        return Err(("OperationError", message));
    }
    Ok((required, limits))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unquantized_timestamps_and_native_extensions_stay_hidden() {
        let names = feature_names(wgt::Features::all());
        assert!(!names.contains(&"timestamp-query"));
        assert!(names.iter().all(|name| !name.starts_with("wgpu")));
        assert!(names.contains(&"depth-clip-control"));
        assert_eq!(names[0], "core-features-and-limits");
    }
}
