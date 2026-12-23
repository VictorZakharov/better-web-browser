//! Canvas drawing buffers and their path to the browser compositor.
//!
//! `canvas` owns the author-visible drawing buffer, `convert` normalizes it to
//! 8-bit sRGB, `export` carries that image to the browser as a GPU surface and
//! `frames` publishes finished surfaces to the realm thread without waiting.
mod canvas;
mod convert;
mod export;
mod frames;
mod interop;
mod shared;
mod snapshot;

pub(crate) use canvas::Canvas;
pub(crate) use convert::Converter;
pub use frames::Export;
pub(crate) use frames::Frames;
pub use snapshot::Snapshot;
pub(crate) use snapshot::SnapshotRequest;
