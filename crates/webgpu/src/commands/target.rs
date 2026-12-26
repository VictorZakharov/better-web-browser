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
        op::END => end(target),
        op::PUSH_DEBUG_GROUP | op::INSERT_DEBUG_MARKER => debug_label(replay, target, operation),
        op::POP_DEBUG_GROUP => pop_debug_group(target),
        op::SET_BIND_GROUP => set_bind_group(replay, target),
        op::SET_IMMEDIATES => set_immediates(replay, target),
        op::SET_PIPELINE => set_pipeline(replay, target),
        op::DISPATCH_WORKGROUPS => dispatch(replay, target),
        op::DISPATCH_WORKGROUPS_INDIRECT => dispatch_indirect(replay, target),
        _ => draw(replay, target, operation),
    }
}

fn end(target: &mut Target) -> Result<(), String> {
    on!(target, [Render, Compute], pass => pass.end());
    Ok(())
}

fn debug_label(replay: &mut Replay<'_>, target: &mut Target, operation: u32) -> Result<(), String> {
    let label = replay.string()?;
    let push = operation == op::PUSH_DEBUG_GROUP;
    match &mut target.recorder {
        Recorder::Render(pass) if push => pass.push_debug_group(label, 0),
        Recorder::Render(pass) => pass.insert_debug_marker(label, 0),
        Recorder::Compute(pass) if push => pass.push_debug_group(label, 0),
        Recorder::Compute(pass) => pass.insert_debug_marker(label, 0),
        Recorder::Bundle(bundle) if push => bundle.push_debug_group(label),
        Recorder::Bundle(bundle) => bundle.insert_debug_marker(label),
    }
    Ok(())
}

fn pop_debug_group(target: &mut Target) -> Result<(), String> {
    on!(target, [Render, Compute, Bundle], pass => pass.pop_debug_group());
    Ok(())
}

fn set_bind_group(replay: &mut Replay<'_>, target: &mut Target) -> Result<(), String> {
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
    Ok(())
}

fn set_immediates(replay: &mut Replay<'_>, target: &mut Target) -> Result<(), String> {
    let offset = replay.reader.u32()?;
    // Whole 32-bit words; the bindings reject other sizes.
    let mut data = Vec::new();
    for _ in 0..replay.reader.count()? {
        data.extend_from_slice(&replay.reader.u32()?.to_le_bytes());
    }
    on!(target, [Render, Compute, Bundle], pass => pass.set_immediates(offset, &data));
    Ok(())
}

fn set_pipeline(replay: &mut Replay<'_>, target: &mut Target) -> Result<(), String> {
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
    Ok(())
}

fn dispatch(replay: &mut Replay<'_>, target: &mut Target) -> Result<(), String> {
    let [x, y, z] = replay.reader.u32s()?;
    on!(target, [Compute], pass => pass.dispatch_workgroups(x, y, z));
    Ok(())
}

fn dispatch_indirect(replay: &mut Replay<'_>, target: &mut Target) -> Result<(), String> {
    let (buffer, offset) = (replay.buffer()?, replay.reader.u64()?);
    on!(target, [Compute], pass => pass.dispatch_workgroups_indirect(buffer, offset));
    Ok(())
}

fn draw(replay: &mut Replay<'_>, target: &mut Target, operation: u32) -> Result<(), String> {
    if matches!(
        operation,
        op::DRAW | op::DRAW_INDEXED | op::DRAW_INDIRECT | op::DRAW_INDEXED_INDIRECT
    ) {
        target.info.draws += 1;
    }
    match operation {
        op::SET_INDEX_BUFFER => set_index_buffer(replay, target),
        op::SET_VERTEX_BUFFER => set_vertex_buffer(replay, target),
        op::DRAW => {
            let [vertices, instances, first_vertex, first_instance] = replay.reader.u32s()?;
            on!(target, [Render, Bundle],
                pass => pass.draw(vertices, instances, first_vertex, first_instance));
            Ok(())
        }
        op::DRAW_INDEXED => draw_indexed(replay, target),
        op::DRAW_INDIRECT | op::DRAW_INDEXED_INDIRECT => draw_indirect(replay, target, operation),
        _ => {
            let Recorder::Render(pass) = &mut target.recorder else {
                return Err("command does not exist on this recorder".into());
            };
            super::render_pass::command(replay, pass, &mut target.info.draws, operation)
        }
    }
}

fn set_index_buffer(replay: &mut Replay<'_>, target: &mut Target) -> Result<(), String> {
    let buffer = replay.buffer()?;
    let format = match replay.reader.u32()? {
        16 => wgt::IndexFormat::Uint16,
        32 => wgt::IndexFormat::Uint32,
        _ => return Err("unknown index format".into()),
    };
    let (offset, size) = (replay.reader.u64()?, replay.reader.optional_u64()?);
    on!(target, [Render, Bundle],
        pass => pass.set_index_buffer(buffer, format, offset, size));
    Ok(())
}

fn set_vertex_buffer(replay: &mut Replay<'_>, target: &mut Target) -> Result<(), String> {
    let slot = replay.reader.u32()?;
    let buffer: Option<Arc<_>> = match replay.reader.u64()? {
        0 => None,
        id => Some(replay.objects.buffer(id)?),
    };
    let (offset, size) = (replay.reader.u64()?, replay.reader.optional_u64()?);
    on!(target, [Render, Bundle],
        pass => pass.set_vertex_buffer(slot, buffer, offset, size));
    Ok(())
}

fn draw_indexed(replay: &mut Replay<'_>, target: &mut Target) -> Result<(), String> {
    let [indices, instances, first] = replay.reader.u32s()?;
    let (base, first_instance) = (replay.reader.i32()?, replay.reader.u32()?);
    on!(target, [Render, Bundle],
        pass => pass.draw_indexed(indices, instances, first, base, first_instance));
    Ok(())
}

fn draw_indirect(
    replay: &mut Replay<'_>,
    target: &mut Target,
    operation: u32,
) -> Result<(), String> {
    let (buffer, offset) = (replay.buffer()?, replay.reader.u64()?);
    if operation == op::DRAW_INDIRECT {
        on!(target, [Render, Bundle], pass => pass.draw_indirect(buffer, offset));
    } else {
        on!(target, [Render, Bundle], pass => pass.draw_indexed_indirect(buffer, offset));
    }
    Ok(())
}
