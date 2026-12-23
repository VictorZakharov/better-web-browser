//! Messages from one JavaScript realm to its WebGPU owner thread.
//!
//! JavaScript allocates every object identity and posts messages in call order,
//! so creating or using an object never waits for the owner. The bindings have
//! already converted Web IDL types; this decoder still rejects anything else.
use serde::Deserialize;

pub(crate) mod bindings;
pub(crate) mod passes;
pub(crate) mod pipelines;
pub(crate) mod textures;

pub(crate) type Id = u64;

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(crate) enum Message {
    RequestAdapter {
        id: Id,
        request: u64,
        #[serde(default)]
        power_preference: String,
        #[serde(default)]
        force_fallback_adapter: bool,
    },
    RequestDevice {
        adapter: Id,
        id: Id,
        request: u64,
        #[serde(default)]
        label: String,
        #[serde(default)]
        features: Vec<String>,
        #[serde(default)]
        limits: serde_json::Map<String, serde_json::Value>,
    },
    DestroyDevice {
        device: Id,
    },
    PushErrorScope {
        device: Id,
        filter: Filter,
    },
    PopErrorScope {
        device: Id,
        request: u64,
    },
    /// A validation error that only the bindings can observe, such as recording
    /// into a finished encoder. It still enters the device's error scopes.
    ReportError {
        device: Id,
        message: String,
    },

    CreateBuffer {
        device: Id,
        id: Id,
        #[serde(default)]
        label: String,
        size: u64,
        usage: u32,
        #[serde(default)]
        mapped: bool,
    },
    MapBuffer {
        device: Id,
        buffer: Id,
        request: u64,
        mode: u32,
        offset: u64,
        #[serde(default)]
        size: Option<u64>,
    },
    /// Bytes: the author's concatenated written ranges.
    WriteMapped {
        buffer: Id,
        ranges: Vec<(u64, u64)>,
    },
    UnmapBuffer {
        buffer: Id,
    },
    Destroy {
        id: Id,
    },
    Release {
        ids: Vec<Id>,
    },

    CreateTexture(textures::Texture),
    CreateView(textures::View),
    CreateSampler(textures::Sampler),
    ImportExternalTexture(textures::ExternalTexture),
    CreateQuerySet {
        device: Id,
        id: Id,
        #[serde(default)]
        label: String,
        #[serde(rename = "type")]
        kind: String,
        count: u32,
    },

    CreateBindGroupLayout(bindings::BindGroupLayout),
    CreatePipelineLayout(bindings::PipelineLayout),
    CreateBindGroup(bindings::BindGroup),
    CreateShaderModule {
        device: Id,
        id: Id,
        #[serde(default)]
        label: String,
        code: String,
    },
    CompilationInfo {
        module: Id,
        request: u64,
    },
    CreateComputePipeline(pipelines::Compute),
    CreateRenderPipeline(Box<pipelines::Render>),
    PipelineLayoutOf {
        pipeline: Id,
        id: Id,
        index: u32,
    },

    /// Bytes: a little-endian `f64` command packet. See `commands`.
    EncodeCommands {
        device: Id,
        id: Id,
        #[serde(default)]
        label: String,
        #[serde(default)]
        finish_label: String,
        #[serde(default)]
        strings: Vec<String>,
    },
    EncodeBundle {
        device: Id,
        id: Id,
        layout: passes::BundleLayout,
        #[serde(default)]
        finish_label: String,
        #[serde(default)]
        strings: Vec<String>,
    },

    Submit {
        device: Id,
        buffers: Vec<Id>,
    },
    WorkDone {
        device: Id,
        request: u64,
    },
    WriteBuffer {
        device: Id,
        buffer: Id,
        offset: u64,
    },
    WriteTexture {
        device: Id,
        destination: textures::CopyTexture,
        layout: textures::BufferLayout,
        size: [u32; 3],
    },
    CopyExternalImage(textures::ExternalImage),

    ConfigureCanvas(textures::Canvas),
    UnconfigureCanvas {
        canvas: Id,
    },
    CurrentTexture {
        canvas: Id,
        id: Id,
    },
    PresentCanvas {
        canvas: Id,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Filter {
    Validation,
    OutOfMemory,
    Internal,
}

/// Present members only; `null` and a missing member both mean "not provided".
pub(crate) fn label(value: &str) -> wgpu_core::Label<'_> {
    (!value.is_empty()).then(|| value.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_operations_and_mistyped_members_are_rejected() {
        assert!(serde_json::from_str::<Message>(r#"{"op":"launch"}"#).is_err());
        assert!(serde_json::from_str::<Message>(r#"{"op":"destroy","id":-1}"#).is_err());
        assert!(serde_json::from_str::<Message>(r#"{"op":"destroy","id":"1"}"#).is_err());
        assert!(matches!(
            serde_json::from_str(r#"{"op":"destroy","id":7}"#),
            Ok(Message::Destroy { id: 7 })
        ));
    }
}
