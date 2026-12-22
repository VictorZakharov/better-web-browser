// Shared WebGPU bootstrap. Window and Worker differ only in their navigator.
// The bindings run in their own function, and only in secure contexts.
macro_rules! webgpu_bootstrap {
    ($navigator:literal) => {
        concat!(
            "if (host('webGpuSecureContext')) (webGpuNavigator => {\nconst webGpuOperations = ",
            // The packet table is owned by the native WebGPU crate.
            include_str!("../../../crates/webgpu/src/commands/operations.json"),
            ";\n",
            include_str!("bootstrap/webgpu/idl.js"),
            include_str!("bootstrap/webgpu/enums.js"),
            include_str!("bootstrap/webgpu/objects.js"),
            include_str!("bootstrap/webgpu/errors.js"),
            include_str!("bootstrap/webgpu/adapter.js"),
            include_str!("bootstrap/webgpu/device.js"),
            include_str!("bootstrap/webgpu/buffers.js"),
            include_str!("bootstrap/webgpu/textures.js"),
            include_str!("bootstrap/webgpu/pipelines.js"),
            include_str!("bootstrap/webgpu/encoders.js"),
            include_str!("bootstrap/webgpu/passes.js"),
            include_str!("bootstrap/webgpu/queue.js"),
            include_str!("bootstrap/webgpu/canvas.js"),
            include_str!("bootstrap/webgpu/install.js"),
            "})(",
            $navigator,
            ");\n",
        )
    };
}
pub(super) use webgpu_bootstrap;
