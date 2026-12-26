//! H.264 of live connections. Each picture is handed over by itself, and both transforms are told
//! to hold nothing back.

mod decoder;
mod encoder;
#[cfg(test)]
mod tests;

use super::h264::{empty_sample, media_sample};
use super::{ComApartment, MediaFoundation};
use crate::media_protocol::{LiveVideoPicture, LiveVideoWork};
use std::collections::HashMap;
use std::mem::ManuallyDrop;
use windows::Win32::Media::MediaFoundation::{
    IMFSample, IMFTransform, MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE,
    MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_DATA_BUFFER,
    MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
};

/// Streams of one page at once.
const MAX_STREAMS: usize = 32;

pub(in crate::media_process) enum LiveVideoResult {
    /// The input was taken in and nothing came out yet.
    Nothing,
    Decoded(Picture),
    Encoded {
        key_frame: bool,
        bytes: Vec<u8>,
    },
}

/// Tightly packed NV12.
pub(in crate::media_process) struct Picture {
    pub width: u32,
    pub height: u32,
    pub nv12: Vec<u8>,
}

enum Codec {
    Decoder(decoder::Decoder),
    Encoder(encoder::Encoder),
}

#[derive(Default)]
pub(in crate::media_process) struct LiveVideo {
    streams: HashMap<u64, Codec>,
    // After the transforms, which need them to the end.
    platform: Option<(MediaFoundation, ComApartment)>,
}

impl LiveVideo {
    pub(in crate::media_process) fn process(
        &mut self,
        picture: LiveVideoPicture,
        bytes: &[u8],
    ) -> Result<LiveVideoResult, String> {
        if self.platform.is_none() {
            let apartment = ComApartment::initialize()
                .map_err(|status| format!("initialize live video: HRESULT {status:#x}"))?;
            let foundation = MediaFoundation::start()
                .map_err(|status| format!("start live video: HRESULT {status:#x}"))?;
            self.platform = Some((foundation, apartment));
        }
        if self.streams.len() >= MAX_STREAMS && !self.streams.contains_key(&picture.stream_id) {
            return Err("too many live video streams".into());
        }
        let result = self.run(picture, bytes);
        if result.is_err() {
            // The next picture starts anew, with a transform that saw nothing of the fault.
            self.streams.remove(&picture.stream_id);
        }
        result
    }

    fn run(&mut self, picture: LiveVideoPicture, bytes: &[u8]) -> Result<LiveVideoResult, String> {
        let time = picture.timestamp_100ns as i64;
        match picture.work {
            LiveVideoWork::Decode => {
                let codec = match self.streams.remove(&picture.stream_id) {
                    Some(Codec::Decoder(decoder)) => decoder,
                    _ => decoder::Decoder::open()?,
                };
                let entry = self.streams.entry(picture.stream_id);
                let Codec::Decoder(decoder) = entry.insert_entry(Codec::Decoder(codec)).into_mut()
                else {
                    unreachable!("just inserted");
                };
                Ok(decoder
                    .decode(bytes, time)?
                    .map_or(LiveVideoResult::Nothing, LiveVideoResult::Decoded))
            }
            LiveVideoWork::Encode {
                width,
                height,
                bits_per_second,
                key_frame,
            } => {
                let codec = match self.streams.remove(&picture.stream_id) {
                    Some(Codec::Encoder(encoder)) if encoder.size() == (width, height) => encoder,
                    _ => encoder::Encoder::open(width, height, bits_per_second)?,
                };
                let entry = self.streams.entry(picture.stream_id);
                let Codec::Encoder(encoder) = entry.insert_entry(Codec::Encoder(codec)).into_mut()
                else {
                    unreachable!("just inserted");
                };
                encoder.encode(bytes, time, bits_per_second, key_frame)
            }
        }
    }

    pub(in crate::media_process) fn close(&mut self, stream: u64) {
        self.streams.remove(&stream);
    }
}

fn start(transform: &IMFTransform) -> Result<(), String> {
    // SAFETY: Both messages take no parameter.
    unsafe {
        transform
            .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
            .and_then(|()| transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0))
    }
    .map_err(|error| format!("start live video transform: {error}"))
}

enum Output {
    Sample(IMFSample),
    NeedInput,
    FormatChanged,
}

fn pull(transform: &IMFTransform, minimum: u32) -> Result<Output, String> {
    // SAFETY: The stream exists, and `output` outlives the call that fills it.
    unsafe {
        let info = transform
            .GetOutputStreamInfo(0)
            .map_err(|error| format!("read live video output: {error}"))?;
        let provides =
            MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0;
        let sample = if info.dwFlags & provides as u32 != 0 {
            None
        } else {
            Some(empty_sample(info.cbSize.max(minimum))?)
        };
        let mut output = MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: 0,
            pSample: ManuallyDrop::new(sample),
            dwStatus: 0,
            pEvents: ManuallyDrop::new(None),
        };
        let mut status = 0;
        let result = transform.ProcessOutput(0, std::slice::from_mut(&mut output), &mut status);
        let sample = ManuallyDrop::take(&mut output.pSample);
        drop(ManuallyDrop::take(&mut output.pEvents));
        match result {
            Ok(()) => sample
                .map(Output::Sample)
                .ok_or_else(|| "live video transform returned no sample".into()),
            Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(Output::NeedInput),
            Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => Ok(Output::FormatChanged),
            Err(error) => Err(format!("process live video: {error}")),
        }
    }
}
