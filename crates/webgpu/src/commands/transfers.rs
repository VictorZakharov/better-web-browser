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
            buffer: self.buffer()?,
            layout: wgt::TexelCopyBufferLayout {
                offset: self.reader.u64()?,
                bytes_per_row: self.reader.optional_u32()?,
                rows_per_image: self.reader.optional_u32()?,
            },
        })
    }

    fn texture_side(&mut self) -> Result<wgt::TexelCopyTextureInfo<Arc<Texture>>, String> {
        let texture = self.objects.texture(self.reader.u64()?)?;
        let [mip_level, x, y, z, aspect] = self.reader.u32s()?;
        Ok(wgt::TexelCopyTextureInfo {
            texture,
            mip_level,
            origin: wgt::Origin3d { x, y, z },
            aspect: match aspect {
                0 => wgt::TextureAspect::All,
                1 => wgt::TextureAspect::StencilOnly,
                2 => wgt::TextureAspect::DepthOnly,
                _ => return Err("unknown texture aspect".into()),
            },
        })
    }

    fn copy_size(&mut self) -> Result<wgt::Extent3d, String> {
        self.reader.u32s().map(extent)
    }

    fn copy_buffer_to_buffer(&mut self, encoder: &Arc<CommandEncoder>) -> Result<(), String> {
        let (source, source_offset) = (self.buffer()?, self.reader.u64()?);
        let (destination, destination_offset) = (self.buffer()?, self.reader.u64()?);
        let size = self.reader.optional_u64()?;
        encoder.copy_buffer_to_buffer(source, source_offset, destination, destination_offset, size);
        Ok(())
    }

    fn copy_buffer_to_texture(&mut self, encoder: &Arc<CommandEncoder>) -> Result<(), String> {
        let (source, destination) = (self.buffer_side()?, self.texture_side()?);
        encoder.copy_buffer_to_texture(&source, &destination, &self.copy_size()?);
        Ok(())
    }

    fn copy_texture_to_buffer(&mut self, encoder: &Arc<CommandEncoder>) -> Result<(), String> {
        let (destination, source) = (self.buffer_side()?, self.texture_side()?);
        encoder.copy_texture_to_buffer(&source, &destination, &self.copy_size()?);
        Ok(())
    }

    fn copy_texture_to_texture(&mut self, encoder: &Arc<CommandEncoder>) -> Result<(), String> {
        let (source, destination) = (self.texture_side()?, self.texture_side()?);
        encoder.copy_texture_to_texture(&source, &destination, &self.copy_size()?);
        Ok(())
    }

    fn clear_buffer(&mut self, encoder: &Arc<CommandEncoder>) -> Result<(), String> {
        let buffer = self.buffer()?;
        let (offset, size) = (self.reader.u64()?, self.reader.optional_u64()?);
        encoder.clear_buffer(buffer, offset, size);
        Ok(())
    }

    fn resolve_query_set(&mut self, encoder: &Arc<CommandEncoder>) -> Result<(), String> {
        let queries = self.objects.query_set(self.reader.u64()?)?;
        let [first, count] = self.reader.u32s()?;
        let (destination, offset) = (self.buffer()?, self.reader.u64()?);
        encoder.resolve_query_set(queries, first, count, destination, offset);
        Ok(())
    }
}

pub(super) fn command(
    replay: &mut Replay<'_>,
    encoder: &Arc<CommandEncoder>,
    operation: u32,
) -> Result<(), String> {
    match operation {
        op::COPY_BUFFER_TO_BUFFER => replay.copy_buffer_to_buffer(encoder),
        op::COPY_BUFFER_TO_TEXTURE => replay.copy_buffer_to_texture(encoder),
        op::COPY_TEXTURE_TO_BUFFER => replay.copy_texture_to_buffer(encoder),
        op::COPY_TEXTURE_TO_TEXTURE => replay.copy_texture_to_texture(encoder),
        op::CLEAR_BUFFER => replay.clear_buffer(encoder),
        op::RESOLVE_QUERY_SET => replay.resolve_query_set(encoder),
        _ => Err(format!("unknown encoder operation {operation}")),
    }
}
