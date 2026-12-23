//! Submission, queue writes and completion promises.
use super::convert::extent;
use super::device::Completed;
use super::{Handled, Owner};
use crate::protocol::{Id, textures};
use wgpu_core::resource::Texture;
use wgpu_types as wgt;

impl Owner {
    pub(super) fn copy_target(
        &self,
        target: &textures::CopyTexture,
    ) -> Result<wgt::TexelCopyTextureInfo<std::sync::Arc<Texture>>, String> {
        let [x, y, z] = target.origin;
        Ok(wgt::TexelCopyTextureInfo {
            texture: self.objects.texture(target.texture)?,
            mip_level: target.mip_level,
            origin: wgt::Origin3d { x, y, z },
            aspect: target.aspect,
        })
    }

    pub(super) fn submit(&mut self, device: Id, buffers: &[Id]) -> Handled {
        let device = self.objects.device(device)?;
        let buffers = buffers
            .iter()
            .map(|id| self.objects.command_buffer(*id))
            .collect::<Result<Vec<_>, _>>()?;
        device.queue.submit(&buffers);
        device.touch();
        device.arm(&self.waiter);
        Ok(())
    }

    pub(super) fn work_done(&mut self, device: Id, request: u64) -> Handled {
        let device = self.objects.device(device)?;
        let completed = device.expect_callback();
        device.queue.on_submitted_work_done(Box::new(move || {
            completed
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push(Completed::WorkDone(request));
        }));
        self.poll(&device);
        Ok(())
    }

    pub(super) fn write_buffer(
        &mut self,
        device: Id,
        buffer: Id,
        offset: u64,
        bytes: &[u8],
    ) -> Handled {
        let device = self.objects.device(device)?;
        let buffer = self.objects.buffer(buffer)?;
        device.queue.write_buffer(buffer, offset, bytes);
        Ok(())
    }

    pub(super) fn write_texture(
        &mut self,
        device: Id,
        target: &textures::CopyTexture,
        layout: textures::BufferLayout,
        size: [u32; 3],
        bytes: &[u8],
    ) -> Handled {
        let device = self.objects.device(device)?;
        device.queue.write_texture(
            self.copy_target(target)?,
            bytes,
            &wgt::TexelCopyBufferLayout {
                offset: layout.offset,
                bytes_per_row: layout.bytes_per_row,
                rows_per_image: layout.rows_per_image,
            },
            &extent(size),
        );
        Ok(())
    }
}
