//! Commands shared by render passes, compute passes and render bundles.
use super::{Replay, op};
use crate::owner::objects::BundleInfo;
use std::sync::Arc;
use wgpu_core::command::{ComputePass, RenderBundleEncoder, RenderPass};
use wgpu_types as wgt;

/// A recorder and what executing its commands later needs to know.
pub(super) struct Target {
    pub(super) recorder: Recorder,
    pub(super) info: BundleInfo,
}

impl Target {
    pub(super) fn new(recorder: Recorder) -> Self {
        Self {
            recorder,
            info: BundleInfo::default(),
        }
    }
}

pub(super) enum Recorder {
    Render(Box<RenderPass>),
    Compute(Box<ComputePass>),
    Bundle(Box<RenderBundleEncoder>),
}

/// Run one call on whichever recorder defines it; the bindings cannot send a
/// call to a recorder whose interface lacks the method.
macro_rules! on {
    ($target:expr, [$($variant:ident),+], $recorder:ident => $call:expr) => {
        match &mut $target.recorder {
            $(Recorder::$variant($recorder) => $call,)+
            #[allow(unreachable_patterns)]
            _ => return Err("command does not exist on this recorder".into()),
        }
    };
}

pub(super) fn command(
    replay: &mut Replay<'_>,
    target: &mut Target,
    operation: u32,
) -> Result<(), String> {
    match operation {
        op::END => on!(target, [Render, Compute], pass => pass.end()),
        op::PUSH_DEBUG_GROUP => match &mut target.recorder {
            Recorder::Render(pass) => pass.push_debug_group(replay.string()?, 0),
            Recorder::Compute(pass) => pass.push_debug_group(replay.string()?, 0),
            Recorder::Bundle(bundle) => bundle.push_debug_group(replay.string()?),
        },
        op::POP_DEBUG_GROUP => {
            on!(target, [Render, Compute, Bundle], pass => pass.pop_debug_group())
        }
        op::INSERT_DEBUG_MARKER => match &mut target.recorder {
            Recorder::Render(pass) => pass.insert_debug_marker(replay.string()?, 0),
            Recorder::Compute(pass) => pass.insert_debug_marker(replay.string()?, 0),
            Recorder::Bundle(bundle) => bundle.insert_debug_marker(replay.string()?),
        },
        op::SET_BIND_GROUP => {
            let index = replay.reader.u32()?;
            let group = match replay.reader.u64()? {
                0 => None,
                id => Some(replay.objects.bind_group(id)?),
            };
            let offsets = (0..replay.reader.count()?)
                .map(|_| replay.reader.u32())
                .collect::<Result<Vec<_>, _>>()?;
            on!(target, [Render, Compute, Bundle],
                pass => pass.set_bind_group(index, group, &offsets));
        }
        op::SET_IMMEDIATES => {
            let offset = replay.reader.u32()?;
            // Whole 32-bit words; the bindings reject other sizes.
            let mut data = Vec::new();
            for _ in 0..replay.reader.count()? {
                data.extend_from_slice(&replay.reader.u32()?.to_le_bytes());
            }
            on!(target, [Render, Compute, Bundle], pass => pass.set_immediates(offset, &data));
        }
        op::SET_PIPELINE => {
            let id = replay.reader.u64()?;
            match &mut target.recorder {
                Recorder::Compute(pass) => pass.set_pipeline(replay.objects.compute_pipeline(id)?),
                Recorder::Render(pass) => pass.set_pipeline(replay.objects.render_pipeline(id)?),
                Recorder::Bundle(bundle) => {
                    let pipeline = replay.objects.render_pipeline(id)?;
                    if target.info.stencil.is_none() && replay.objects.reads_stencil_reference(id) {
                        target.info.stencil = Some(pipeline.clone());
                    }
                    bundle.set_pipeline(pipeline);
                }
            }
        }
        op::DISPATCH_WORKGROUPS => {
            let reader = &mut replay.reader;
            let (x, y, z) = (reader.u32()?, reader.u32()?, reader.u32()?);
            on!(target, [Compute], pass => pass.dispatch_workgroups(x, y, z));
        }
        op::DISPATCH_WORKGROUPS_INDIRECT => {
            let buffer = replay.objects.buffer(replay.reader.u64()?)?;
            let offset = replay.reader.u64()?;
            on!(target, [Compute], pass => pass.dispatch_workgroups_indirect(buffer, offset));
        }
        _ => return draw(replay, target, operation),
    }
    Ok(())
}

fn draw(replay: &mut Replay<'_>, target: &mut Target, operation: u32) -> Result<(), String> {
    if matches!(
        operation,
        op::DRAW | op::DRAW_INDEXED | op::DRAW_INDIRECT | op::DRAW_INDEXED_INDIRECT
    ) {
        target.info.draws += 1;
    }
    let objects = replay.objects;
    let reader = &mut replay.reader;
    match operation {
        op::SET_INDEX_BUFFER => {
            let buffer = objects.buffer(reader.u64()?)?;
            let format = match reader.u32()? {
                16 => wgt::IndexFormat::Uint16,
                32 => wgt::IndexFormat::Uint32,
                _ => return Err("unknown index format".into()),
            };
            let (offset, size) = (reader.u64()?, reader.optional_u64()?);
            on!(target, [Render, Bundle],
                pass => pass.set_index_buffer(buffer, format, offset, size));
        }
        op::SET_VERTEX_BUFFER => {
            let slot = reader.u32()?;
            let buffer: Option<Arc<_>> = match reader.u64()? {
                0 => None,
                id => Some(objects.buffer(id)?),
            };
            let (offset, size) = (reader.u64()?, reader.optional_u64()?);
            on!(target, [Render, Bundle],
                pass => pass.set_vertex_buffer(slot, buffer, offset, size));
        }
        op::DRAW => {
            let (vertices, instances) = (reader.u32()?, reader.u32()?);
            let (first_vertex, first_instance) = (reader.u32()?, reader.u32()?);
            on!(target, [Render, Bundle],
                pass => pass.draw(vertices, instances, first_vertex, first_instance));
        }
        op::DRAW_INDEXED => {
            let (indices, instances, first) = (reader.u32()?, reader.u32()?, reader.u32()?);
            let (base, first_instance) = (reader.i32()?, reader.u32()?);
            on!(target, [Render, Bundle],
                pass => pass.draw_indexed(indices, instances, first, base, first_instance));
        }
        op::DRAW_INDIRECT => {
            let (buffer, offset) = (objects.buffer(reader.u64()?)?, reader.u64()?);
            on!(target, [Render, Bundle], pass => pass.draw_indirect(buffer, offset));
        }
        op::DRAW_INDEXED_INDIRECT => {
            let (buffer, offset) = (objects.buffer(reader.u64()?)?, reader.u64()?);
            on!(target, [Render, Bundle], pass => pass.draw_indexed_indirect(buffer, offset));
        }
        _ => {
            let Recorder::Render(pass) = &mut target.recorder else {
                return Err("command does not exist on this recorder".into());
            };
            return super::render_pass::command(replay, pass, &mut target.info.draws, operation);
        }
    }
    Ok(())
}
