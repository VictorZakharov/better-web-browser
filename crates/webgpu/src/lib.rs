//! Renderer-owned WebGPU devices for Breeze, on wgpu-core and Direct3D 12.
//! See docs/webgpu.md for the ownership, protocol and presentation design.
#![cfg(windows)]
mod backend;
mod commands;
mod events;
mod external_images;
mod host;
mod ledger;
mod owner;
mod presentation;
mod protocol;
mod shader_compiler;

#[doc(hidden)]
pub use backend::select_software_for_tests;
pub use events::Event;
pub use host::WebGpu;
pub use presentation::{Export, Snapshot};
pub use shader_compiler::beside as shader_compiler_beside;

/// Packet operation numbers for the JavaScript command recorders.
pub const OPERATIONS: &str = include_str!("commands/operations.json");
