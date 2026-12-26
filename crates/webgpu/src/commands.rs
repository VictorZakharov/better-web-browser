//! Replays command encoders that JavaScript recorded into numeric packets.
//!
//! One bridge call carries a whole encoder at `finish()`. Recording order is
//! preserved exactly, including calls WebGPU will reject, so wgpu-core reports
//! the same encoder-state errors as if each call had arrived on its own.
use crate::owner::device::Device;
use crate::owner::objects::{BundleInfo, Objects};
use crate::protocol::{label, passes};
use packet::Reader;
use std::num::NonZeroU32;
use std::sync::Arc;
use target::{Recorder, Target};
use wgpu_core::command::{
    CommandBuffer, CommandEncoder, ComputePassDescriptor, PassTimestampWrites, RenderBundle,
    RenderBundleDescriptor, RenderBundleEncoderDescriptor,
};
use wgpu_core::resource::Buffer;
use wgpu_types as wgt;

pub(crate) mod operations;
mod packet;
mod render_pass;
mod target;
mod transfers;

use operations as op;

struct Replay<'a> {
    objects: &'a Objects,
    strings: &'a [String],
    reader: Reader<'a>,
}

impl Replay<'_> {
    fn string(&mut self) -> Result<&str, String> {
        let index = self.reader.u32()? as usize;
        self.strings
            .get(index)
            .map(String::as_str)
            .ok_or_else(|| "command string index is out of range".into())
    }

    fn buffer(&mut self) -> Result<Arc<Buffer>, String> {
        self.objects.buffer(self.reader.u64()?)
    }

    fn json<T: serde::de::DeserializeOwned>(&mut self) -> Result<T, String> {
        serde_json::from_str(self.string()?).map_err(|error| error.to_string())
    }
}

pub(crate) fn encode(
    objects: &Objects,
    device: &Device,
    name: &str,
    finish_name: &str,
    strings: &[String],
    bytes: &[u8],
) -> Result<Arc<CommandBuffer>, String> {
    let encoder = device
        .native
        .create_command_encoder(&wgt::CommandEncoderDescriptor { label: label(name) });
    let mut replay = Replay {
        objects,
        strings,
        reader: Reader::new(bytes)?,
    };
    let passes = replay_passes(&mut replay, &encoder)?;
    let commands = encoder.finish(&wgt::CommandBufferDescriptor {
        label: label(finish_name),
    });
    let exceeded = passes
        .iter()
        .any(|(pass, limit)| pass.info.draws > limit.unwrap_or(u64::MAX));
    drop(passes);
    if exceeded {
        device.validation_error("A render pass exceeds its maxDrawCount".into());
        return Ok(crate::owner::rules::invalid_commands(device));
    }
    Ok(commands)
}

/// Run every command. Returns the passes, each with the draw limit of a render pass.
fn replay_passes(
    replay: &mut Replay<'_>,
    encoder: &Arc<CommandEncoder>,
) -> Result<Vec<(Target, Option<u64>)>, String> {
    let objects = replay.objects;
    // Pass 0 is the encoder itself; the bindings number passes from one.
    let mut passes: Vec<(Target, Option<u64>)> = Vec::new();
    let mut current = 0_usize;
    while let Some(operation) = replay.reader.operation()? {
        match operation {
            op::USE_PASS => {
                current = replay.reader.u32()? as usize;
                if current > passes.len() {
                    return Err("command packet selects an unknown pass".into());
                }
            }
            op::BEGIN_RENDER_PASS => {
                let desc: passes::RenderPass = replay.json()?;
                let pass = render_pass::begin(objects, encoder, &desc)?;
                passes.push((pass, Some(desc.max_draw_count)));
            }
            op::BEGIN_COMPUTE_PASS => {
                let desc: passes::ComputePass = replay.json()?;
                passes.push((begin_compute(objects, encoder, &desc)?, None));
            }
            _ if current == 0 => encoder_command(replay, encoder, operation)?,
            _ => target::command(replay, &mut passes[current - 1].0, operation)?,
        }
    }
    Ok(passes)
}

pub(crate) fn encode_bundle(
    objects: &Objects,
    device: &Device,
    layout: &passes::BundleLayout,
    finish_name: &str,
    strings: &[String],
    bytes: &[u8],
) -> Result<(Arc<RenderBundle>, BundleInfo), String> {
    let encoder = device
        .native
        .create_render_bundle_encoder(&RenderBundleEncoderDescriptor {
            label: label(&layout.label),
            color_formats: layout.color_formats.as_slice().into(),
            depth_stencil: layout.depth_stencil_format.map(|format| {
                wgt::RenderBundleDepthStencil {
                    format,
                    depth_read_only: layout.depth_read_only,
                    stencil_read_only: layout.stencil_read_only,
                }
            }),
            sample_count: layout.sample_count,
            multiview: None::<NonZeroU32>,
        });
    let mut replay = Replay {
        objects,
        strings,
        reader: Reader::new(bytes)?,
    };
    let mut target = Target::new(Recorder::Bundle(encoder));
    while let Some(operation) = replay.reader.operation()? {
        target::command(&mut replay, &mut target, operation)?;
    }
    let info = target.info;
    let Recorder::Bundle(mut encoder) = target.recorder else {
        return Err("render bundle target changed while recording".into());
    };
    let bundle = encoder.finish(&RenderBundleDescriptor {
        label: label(finish_name),
    });
    Ok((bundle, info))
}

fn timestamps(
    objects: &Objects,
    writes: &Option<passes::TimestampWrites>,
) -> Result<Option<PassTimestampWrites>, String> {
    writes
        .as_ref()
        .map(|writes| {
            Ok(PassTimestampWrites {
                query_set: objects.query_set(writes.query_set)?,
                beginning_of_pass_write_index: writes.beginning_of_pass_write_index,
                end_of_pass_write_index: writes.end_of_pass_write_index,
            })
        })
        .transpose()
}

fn begin_compute(
    objects: &Objects,
    encoder: &Arc<CommandEncoder>,
    desc: &passes::ComputePass,
) -> Result<Target, String> {
    Ok(Target::new(Recorder::Compute(Box::new(
        encoder.begin_compute_pass(&ComputePassDescriptor {
            label: label(&desc.label),
            timestamp_writes: timestamps(objects, &desc.timestamp_writes)?,
        }),
    ))))
}

fn encoder_command(
    replay: &mut Replay<'_>,
    encoder: &Arc<CommandEncoder>,
    operation: u32,
) -> Result<(), String> {
    match operation {
        op::PUSH_DEBUG_GROUP => encoder.push_debug_group(replay.string()?),
        op::POP_DEBUG_GROUP => encoder.pop_debug_group(),
        op::INSERT_DEBUG_MARKER => encoder.insert_debug_marker(replay.string()?),
        _ => return transfers::command(replay, encoder, operation),
    }
    Ok(())
}
