//! Copies, clears and query resolution recorded directly on an encoder.
use super::{Replay, op};
use crate::owner::convert::extent;
use std::sync::Arc;
use wgpu_core::command::CommandEncoder;
use wgpu_core::resource::{Buffer, Texture};
use wgpu_types as wgt;

impl Replay<'_> {
    fn buffer_side(&mut self) -> Result<wgt::TexelCopyBufferInfo<Arc<Buffer>>, String> {
        Ok(wgt::TexelCopyBufferInfo {
            buffer: self.objects.buffer(self.reader.u64()?)?,
            layout: wgt::TexelCopyBufferLayout {
                offset: self.reader.u64()?,
                bytes_per_row: self.reader.optional_u32()?,
                rows_per_image: self.reader.optional_u32()?,
            },
        })
    }

    fn texture_side(&mut self) -> Result<wgt::TexelCopyTextureInfo<Arc<Texture>>, String> {
        Ok(wgt::TexelCopyTextureInfo {
            texture: self.objects.texture(self.reader.u64()?)?,
            mip_level: self.reader.u32()?,
            origin: wgt::Origin3d {
                x: self.reader.u32()?,
                y: self.reader.u32()?,
                z: self.reader.u32()?,
            },
            aspect: match self.reader.u32()? {
                0 => wgt::TextureAspect::All,
                1 => wgt::TextureAspect::StencilOnly,
                2 => wgt::TextureAspect::DepthOnly,
                _ => return Err("unknown texture aspect".into()),
            },
        })
    }

    fn copy_size(&mut self) -> Result<wgt::Extent3d, String> {
        Ok(extent([
            self.reader.u32()?,
            self.reader.u32()?,
            self.reader.u32()?,
        ]))
    }
}

pub(super) fn command(
    replay: &mut Replay<'_>,
    encoder: &Arc<CommandEncoder>,
    operation: u32,
) -> Result<(), String> {
    match operation {
        op::COPY_BUFFER_TO_BUFFER => {
            let source = replay.objects.buffer(replay.reader.u64()?)?;
            let source_offset = replay.reader.u64()?;
            let destination = replay.objects.buffer(replay.reader.u64()?)?;
            let destination_offset = replay.reader.u64()?;
            let size = replay.reader.optional_u64()?;
            encoder.copy_buffer_to_buffer(
                source,
                source_offset,
                destination,
                destination_offset,
                size,
            );
        }
        op::COPY_BUFFER_TO_TEXTURE => {
            let (source, destination) = (replay.buffer_side()?, replay.texture_side()?);
            encoder.copy_buffer_to_texture(&source, &destination, &replay.copy_size()?);
        }
        op::COPY_TEXTURE_TO_BUFFER => {
            let (destination, source) = (replay.buffer_side()?, replay.texture_side()?);
            encoder.copy_texture_to_buffer(&source, &destination, &replay.copy_size()?);
        }
        op::COPY_TEXTURE_TO_TEXTURE => {
            let (source, destination) = (replay.texture_side()?, replay.texture_side()?);
            encoder.copy_texture_to_texture(&source, &destination, &replay.copy_size()?);
        }
        op::CLEAR_BUFFER => {
            let buffer = replay.objects.buffer(replay.reader.u64()?)?;
            let (offset, size) = (replay.reader.u64()?, replay.reader.optional_u64()?);
            encoder.clear_buffer(buffer, offset, size);
        }
        op::RESOLVE_QUERY_SET => {
            let queries = replay.objects.query_set(replay.reader.u64()?)?;
            let (first, count) = (replay.reader.u32()?, replay.reader.u32()?);
            let destination = replay.objects.buffer(replay.reader.u64()?)?;
            encoder.resolve_query_set(queries, first, count, destination, replay.reader.u64()?);
        }
        _ => return Err(format!("unknown encoder operation {operation}")),
    }
    Ok(())
}
