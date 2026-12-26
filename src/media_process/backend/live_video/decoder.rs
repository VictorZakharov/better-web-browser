use super::*;
use crate::media_protocol::MAX_LIVE_VIDEO_PIXELS;
use windows::Win32::Media::MediaFoundation::{
    IMFMediaType, MF_LOW_LATENCY, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE,
    MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_SUBTYPE, MFCreateMediaType, MFMediaType_Video,
    MFVideoArea, MFVideoFormat_H264, MFVideoInterlace_MixedInterlaceOrProgressive,
};

const TICKS_PER_PICTURE: u64 = 333_333;
/// NV12 of the largest picture, with the rows that decoders add.
const MAX_SURFACE_BYTES: u64 = 2048 * 1152 * 3 / 2;

/// What a decoded surface holds of the picture.
#[derive(Clone, Copy)]
struct Layout {
    stride: u32,
    x: usize,
    y: usize,
    width: u32,
    height: u32,
}

pub(super) struct Decoder {
    transform: IMFTransform,
    layout: Option<Layout>,
}

impl Decoder {
    pub(super) fn open() -> Result<Self, String> {
        let transform = super::super::h264::activate()?;
        // SAFETY: Every call sets a plain value on an object that this function holds.
        unsafe {
            if let Ok(attributes) = transform.GetAttributes() {
                // Pictures leave at once instead of after the longest reordering allowed.
                let _ = attributes.SetUINT32(&MF_LOW_LATENCY, 1);
            }
            // The size comes from the stream itself.
            let input = MFCreateMediaType()
                .and_then(|input| {
                    input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                    input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
                    input.SetUINT32(
                        &MF_MT_INTERLACE_MODE,
                        MFVideoInterlace_MixedInterlaceOrProgressive.0 as u32,
                    )?;
                    Ok(input)
                })
                .map_err(|error| format!("describe live H.264: {error}"))?;
            transform
                .SetInputType(0, &input, 0)
                .map_err(|error| format!("configure live H.264 decoder: {error}"))?;
        }
        super::super::h264::set_nv12_output(&transform)?;
        start(&transform)?;
        Ok(Self {
            transform,
            layout: None,
        })
    }

    /// The newest picture that `unit` completes.
    pub(super) fn decode(&mut self, unit: &[u8], time: i64) -> Result<Option<Picture>, String> {
        let sample = media_sample(unit, time, TICKS_PER_PICTURE, false)?;
        // SAFETY: The transform takes its own reference.
        unsafe { self.transform.ProcessInput(0, &sample, 0) }
            .map_err(|error| format!("submit live H.264: {error}"))?;
        let mut newest = None;
        loop {
            match pull(&self.transform, 0)? {
                Output::Sample(sample) => newest = Some(sample),
                Output::NeedInput => break,
                Output::FormatChanged => {
                    super::super::h264::set_nv12_output(&self.transform)?;
                    self.layout = None;
                    // What was decoded before has another size.
                    newest = None;
                }
            }
        }
        let Some(sample) = newest else {
            return Ok(None);
        };
        let layout = match self.layout {
            Some(layout) => layout,
            None => *self.layout.insert(layout(&self.transform)?),
        };
        let (bytes, stride) =
            super::super::video_buffer::copy(&sample, layout.stride, MAX_SURFACE_BYTES)?;
        pack(&bytes, Layout { stride, ..layout }).map(Some)
    }
}

fn layout(transform: &IMFTransform) -> Result<Layout, String> {
    // SAFETY: The transform has an output type since it was opened.
    let format = unsafe { transform.GetOutputCurrentType(0) }
        .map_err(|error| format!("read live video format: {error}"))?;
    // SAFETY: Reads an attribute.
    let size = unsafe { format.GetUINT64(&MF_MT_FRAME_SIZE) }
        .map_err(|error| format!("read live video size: {error}"))?;
    let (coded_width, coded_height) = ((size >> 32) as u32, size as u32);
    let shown = aperture(&format).filter(|(x, y, width, height)| {
        x.saturating_add(*width) <= coded_width && y.saturating_add(*height) <= coded_height
    });
    let (x, y, width, height) = shown.unwrap_or((0, 0, coded_width, coded_height));
    let (width, height) = (width & !1, height & !1);
    if width == 0 || height == 0 || width.saturating_mul(height) > MAX_LIVE_VIDEO_PIXELS {
        return Err("live video has an unsupported size".into());
    }
    Ok(Layout {
        stride: super::super::video_buffer::default_stride(&format, coded_width),
        // Colors cover two pixels each way.
        x: (x & !1) as usize,
        y: (y & !1) as usize,
        width,
        height,
    })
}

/// Coded sizes are multiples of 16, and this names the part to show.
fn aperture(format: &IMFMediaType) -> Option<(u32, u32, u32, u32)> {
    let mut bytes = [0_u8; size_of::<MFVideoArea>()];
    // SAFETY: `MFVideoArea` is plain data, and the blob has exactly its size when this succeeds.
    let area = unsafe {
        let mut length = 0;
        format
            .GetBlob(
                &MF_MT_MINIMUM_DISPLAY_APERTURE,
                &mut bytes,
                Some(&raw mut length),
            )
            .ok()?;
        if length as usize != bytes.len() {
            return None;
        }
        std::ptr::read_unaligned(bytes.as_ptr().cast::<MFVideoArea>())
    };
    Some((
        u32::try_from(area.OffsetX.value).ok()?,
        u32::try_from(area.OffsetY.value).ok()?,
        u32::try_from(area.Area.cx).ok()?,
        u32::try_from(area.Area.cy).ok()?,
    ))
}

/// Copies the shown part out of a surface.
fn pack(surface: &[u8], layout: Layout) -> Result<Picture, String> {
    let (width, height) = (layout.width as usize, layout.height as usize);
    let stride = layout.stride as usize;
    // Two thirds of the surface are brightness.
    let rows = surface.len() * 2 / 3 / stride.max(1);
    let mut nv12 = Vec::with_capacity(width * height * 3 / 2);
    let mut copy = |first: usize, count: usize| -> Option<()> {
        for row in first..first + count {
            let start = row * stride + layout.x;
            nv12.extend_from_slice(surface.get(start..start + width)?);
        }
        Some(())
    };
    let fits = layout.x + width <= stride && layout.y + height <= rows;
    fits.then(|| copy(layout.y, height).and_then(|()| copy(rows + layout.y / 2, height / 2)))
        .flatten()
        .ok_or("live video surface is smaller than its picture")?;
    Ok(Picture {
        width: layout.width,
        height: layout.height,
        nv12,
    })
}
