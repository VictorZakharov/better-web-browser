//! Render pass creation and the commands only a render pass defines.
use super::{
    Replay, op,
    target::{Recorder, Target},
    timestamps,
};
use crate::owner::objects::Objects;
use crate::protocol::{label, passes};
use std::sync::Arc;
use wgpu_core::command::{
    CommandEncoder, LoadOp, PassChannel, RenderPass, RenderPassColorAttachment,
    RenderPassDepthStencilAttachment, ResolvedRenderPassDescriptor, StoreOp,
};
use wgpu_types as wgt;

fn store(value: passes::Store) -> StoreOp {
    match value {
        passes::Store::Store => StoreOp::Store,
        passes::Store::Discard => StoreOp::Discard,
    }
}

pub(super) fn begin(
    objects: &Objects,
    encoder: &Arc<CommandEncoder>,
    desc: &passes::RenderPass,
) -> Result<Target, String> {
    let colors = desc
        .color_attachments
        .iter()
        .map(|attachment| {
            let Some(attachment) = attachment else {
                return Ok(None);
            };
            let [r, g, b, a] = attachment.clear_value;
            Ok(Some(RenderPassColorAttachment {
                view: objects.view(attachment.view)?,
                depth_slice: attachment.depth_slice,
                resolve_target: attachment
                    .resolve_target
                    .map(|id| objects.view(id))
                    .transpose()?,
                load_op: match attachment.load_op {
                    passes::Load::Load => LoadOp::Load,
                    passes::Load::Clear => LoadOp::Clear(wgt::Color { r, g, b, a }),
                },
                store_op: store(attachment.store_op),
            }))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let depth_stencil = desc
        .depth_stencil_attachment
        .as_ref()
        .map(|attachment| {
            Ok::<_, String>(RenderPassDepthStencilAttachment {
                view: objects.view(attachment.view)?,
                depth: PassChannel {
                    load_op: attachment.depth_load_op.map(|load| match load {
                        passes::Load::Load => LoadOp::Load,
                        // A missing clear value is wgpu-core's error to report.
                        passes::Load::Clear => LoadOp::Clear(attachment.depth_clear_value),
                    }),
                    store_op: attachment.depth_store_op.map(store),
                    read_only: attachment.depth_read_only,
                },
                stencil: PassChannel {
                    load_op: attachment.stencil_load_op.map(|load| match load {
                        passes::Load::Load => LoadOp::Load,
                        passes::Load::Clear => LoadOp::Clear(Some(attachment.stencil_clear_value)),
                    }),
                    store_op: attachment.stencil_store_op.map(store),
                    read_only: attachment.stencil_read_only,
                },
            })
        })
        .transpose()?;
    let mut pass = encoder.begin_render_pass(ResolvedRenderPassDescriptor {
        label: label(&desc.label),
        color_attachments: colors.into(),
        depth_stencil_attachment: depth_stencil,
        timestamp_writes: timestamps(objects, &desc.timestamp_writes)?,
        occlusion_query_set: desc
            .occlusion_query_set
            .map(|id| objects.query_set(id))
            .transpose()?,
        multiview_mask: None,
    });
    // wgpu-core demands an explicit constant where WebGPU starts from zero.
    pass.set_blend_constant(wgt::Color::TRANSPARENT);
    Ok(Target::new(Recorder::Render(Box::new(pass))))
}

pub(super) fn command(
    replay: &mut Replay<'_>,
    pass: &mut RenderPass,
    draws: &mut u64,
    operation: u32,
) -> Result<(), String> {
    let reader = &mut replay.reader;
    match operation {
        op::SET_VIEWPORT => {
            let (x, y) = (reader.f32()?, reader.f32()?);
            let (width, height) = (reader.f32()?, reader.f32()?);
            let (near, far) = (reader.f32()?, reader.f32()?);
            pass.set_viewport(x, y, width, height, near, far);
        }
        op::SET_SCISSOR_RECT => {
            let (x, y) = (reader.u32()?, reader.u32()?);
            let (width, height) = (reader.u32()?, reader.u32()?);
            pass.set_scissor_rect(x, y, width, height);
        }
        op::SET_BLEND_CONSTANT => pass.set_blend_constant(wgt::Color {
            r: reader.number()?,
            g: reader.number()?,
            b: reader.number()?,
            a: reader.number()?,
        }),
        op::SET_STENCIL_REFERENCE => pass.set_stencil_reference(reader.u32()?),
        op::BEGIN_OCCLUSION_QUERY => pass.begin_occlusion_query(reader.u32()?),
        op::END_OCCLUSION_QUERY => pass.end_occlusion_query(),
        op::EXECUTE_BUNDLES => {
            let mut bundles = Vec::new();
            for _ in 0..reader.count()? {
                let id = reader.u64()?;
                bundles.push(replay.objects.bundle(id)?);
                let info = replay.objects.bundle_info(id);
                *draws = draws.saturating_add(info.draws);
                // wgpu-core sends the stencil reference to the driver only when
                // the pass itself sets a pipeline that reads it. Bundles do not
                // count, and they reset the pass's pipeline afterwards anyway.
                if let Some(pipeline) = info.stencil {
                    pass.set_pipeline(pipeline);
                }
            }
            pass.execute_bundles(&bundles);
        }
        _ => return Err(format!("unknown command operation {operation}")),
    }
    Ok(())
}
