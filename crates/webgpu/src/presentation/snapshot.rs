//! Synchronous CPU copies of a canvas image.
use super::convert;
use crate::owner::Owner;
use crate::protocol::Id;
use std::sync::mpsc::Sender;
use std::time::Duration;
use wgpu_types as wgt;

const READ_TIMEOUT: Duration = Duration::from_secs(5);

/// Straight-alpha RGBA8 rows, top to bottom and tightly packed.
#[derive(Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

pub(crate) struct SnapshotRequest {
    pub(crate) canvas: Id,
    pub(crate) reply: Sender<Option<Snapshot>>,
}

impl Owner {
    pub(crate) fn snapshot(&mut self, id: Id) -> Option<Snapshot> {
        let canvas = self.canvases.get_mut(&id)?;
        canvas.settle_current().ok()?;
        let buffer = canvas.buffer.as_ref()?;
        let (width, height) = (canvas.desc.width, canvas.desc.height);
        let conversion = canvas.conversion(wgt::TextureFormat::Rgba8Unorm);
        let device = canvas.device.clone();
        let row = width.checked_mul(4)?;
        let stride = row.next_multiple_of(wgt::COPY_BYTES_PER_ROW_ALIGNMENT);
        let size = u64::from(stride) * u64::from(height);
        if !crate::ledger::admits(size.checked_mul(2)?) {
            return None;
        }
        let extent = wgt::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let readback = device
            .privately(|| {
                let target = device.native.create_texture(&wgt::TextureDescriptor {
                    label: None,
                    size: extent,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgt::TextureDimension::D2,
                    format: wgt::TextureFormat::Rgba8Unorm,
                    usage: wgt::TextureUsages::RENDER_ATTACHMENT | wgt::TextureUsages::COPY_SRC,
                    view_formats: Vec::new(),
                    texture_binding_view_dimension: None,
                });
                let readback = device.native.create_buffer(&wgt::BufferDescriptor {
                    label: None,
                    size,
                    usage: wgt::BufferUsages::MAP_READ | wgt::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let encoder = device.native.create_command_encoder(&Default::default());
                device.converter.draw(
                    &device,
                    &encoder,
                    &buffer.view,
                    &target.create_view(&Default::default()),
                    conversion,
                );
                convert::hand_over(&encoder, &buffer.private);
                encoder.copy_texture_to_buffer(
                    &wgt::TexelCopyTextureInfo {
                        texture: target,
                        mip_level: 0,
                        origin: wgt::Origin3d::ZERO,
                        aspect: wgt::TextureAspect::All,
                    },
                    &wgt::TexelCopyBufferInfo {
                        buffer: readback.clone(),
                        layout: wgt::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(stride),
                            rows_per_image: None,
                        },
                    },
                    &extent,
                );
                device.queue.submit(&[encoder.finish(&Default::default())]);
                readback.map_async(wgt::MapMode::Read, 0, None, None);
                readback
            })
            .ok()?;
        let _ = device.native.poll(wgt::PollType::Wait {
            submission_index: None,
            timeout: Some(READ_TIMEOUT),
        });
        let mapping = readback.get_mapped_range(0, None).ok()?;
        let mut pixels = tight_rows(
            mapping.read_slice(),
            stride as usize,
            row as usize,
            height as usize,
        )?;
        drop(mapping);
        readback.destroy();
        breeze_platform::pixels::unpremultiply_rgba(&mut pixels);
        device.touch();
        self.poll(&device);
        Some(Snapshot {
            width,
            height,
            pixels,
        })
    }
}

/// The first `row` bytes of each stride. None when there is no memory for them.
fn tight_rows(source: &[u8], stride: usize, row: usize, height: usize) -> Option<Vec<u8>> {
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(row * height).ok()?;
    for line in source.chunks(stride) {
        pixels.extend_from_slice(&line[..row]);
    }
    Some(pixels)
}
