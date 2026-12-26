use super::*;
use windows::Win32::Media::MediaFoundation::{
    CODECAPI_AVEncCommonMeanBitRate, CODECAPI_AVEncCommonRateControlMode, CODECAPI_AVEncMPVGOPSize,
    CODECAPI_AVEncVideoForceKeyFrame, CODECAPI_AVLowLatencyMode, ICodecAPI, IMFMediaType,
    MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE,
    MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MFCreateMediaType,
    MFMediaType_Video, MFSampleExtension_CleanPoint, MFT_CATEGORY_VIDEO_ENCODER,
    MFVideoFormat_H264, MFVideoFormat_NV12, MFVideoInterlace_Progressive,
    eAVEncCommonRateControlMode_LowDelayVBR, eAVEncH264VProfile_ConstrainedBase,
};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{GUID, Interface};

const PICTURES_PER_SECOND: u64 = 30;
const TICKS_PER_PICTURE: u64 = 10_000_000 / PICTURES_PER_SECOND;
/// Receivers ask for key frames, so the encoder adds almost none by itself.
const PICTURES_PER_GROUP: u32 = 3_000;

pub(super) struct Encoder {
    transform: IMFTransform,
    control: ICodecAPI,
    width: u32,
    height: u32,
    bits_per_second: u32,
}

impl Encoder {
    pub(super) fn open(width: u32, height: u32, bits_per_second: u32) -> Result<Self, String> {
        let transform = super::super::h264::activate_as(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFVideoFormat_NV12,
            MFVideoFormat_H264,
        )?;
        let control: ICodecAPI = transform
            .cast()
            .map_err(|error| format!("control live H.264 encoder: {error}"))?;
        let set = |property: &GUID, value: VARIANT| {
            // SAFETY: Both are read during the call only.
            unsafe { control.SetValue(property, &value) }
        };
        // Encoders that lack one of these still work, with more delay.
        let _ = set(&CODECAPI_AVLowLatencyMode, true.into());
        let mode = eAVEncCommonRateControlMode_LowDelayVBR.0 as u32;
        let _ = set(&CODECAPI_AVEncCommonRateControlMode, mode.into());
        let _ = set(&CODECAPI_AVEncMPVGOPSize, PICTURES_PER_GROUP.into());
        let _ = set(&CODECAPI_AVEncCommonMeanBitRate, bits_per_second.into());
        let output = format(MFVideoFormat_H264, width, height)
            .and_then(|output| {
                // SAFETY: Sets plain values.
                unsafe {
                    output.SetUINT32(&MF_MT_AVG_BITRATE, bits_per_second)?;
                    output.SetUINT32(
                        &MF_MT_MPEG2_PROFILE,
                        eAVEncH264VProfile_ConstrainedBase.0 as u32,
                    )?;
                }
                Ok(output)
            })
            .map_err(|error| format!("describe live H.264: {error}"))?;
        let input = format(MFVideoFormat_NV12, width, height)
            .map_err(|error| format!("describe live pictures: {error}"))?;
        // An encoder derives the inputs that it accepts from its output, which goes first.
        // SAFETY: The transform takes its own references.
        unsafe {
            transform
                .SetOutputType(0, &output, 0)
                .and_then(|()| transform.SetInputType(0, &input, 0))
        }
        .map_err(|error| format!("configure live H.264 encoder: {error}"))?;
        start(&transform)?;
        Ok(Self {
            transform,
            control,
            width,
            height,
            bits_per_second,
        })
    }

    pub(super) fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub(super) fn encode(
        &mut self,
        nv12: &[u8],
        time: i64,
        bits_per_second: u32,
        key_frame: bool,
    ) -> Result<LiveVideoResult, String> {
        // SAFETY: Both are read during the call only.
        let set = |property: &GUID, value: u32| unsafe {
            self.control.SetValue(property, &VARIANT::from(value))
        };
        if bits_per_second != self.bits_per_second {
            let _ = set(&CODECAPI_AVEncCommonMeanBitRate, bits_per_second);
            self.bits_per_second = bits_per_second;
        }
        if key_frame {
            set(&CODECAPI_AVEncVideoForceKeyFrame, 1)
                .map_err(|error| format!("ask for an H.264 key frame: {error}"))?;
        }
        let sample = media_sample(nv12, time, TICKS_PER_PICTURE, false)?;
        // SAFETY: The transform takes its own reference.
        unsafe { self.transform.ProcessInput(0, &sample, 0) }
            .map_err(|error| format!("submit live picture: {error}"))?;
        let (mut key_frame, mut bytes) = (false, Vec::new());
        loop {
            match pull(&self.transform, nv12.len() as u32)? {
                Output::Sample(sample) => {
                    // SAFETY: Reads an attribute.
                    let clean = unsafe { sample.GetUINT32(&MFSampleExtension_CleanPoint) };
                    key_frame |= clean.is_ok_and(|clean| clean != 0);
                    bytes.extend(super::super::stream::copy_sample(
                        &sample,
                        "H.264",
                        crate::media_protocol::MAX_LIVE_VIDEO_PICTURE_BYTES,
                    )?);
                }
                Output::NeedInput => break,
                Output::FormatChanged => {
                    return Err("live H.264 encoder changed its format".into());
                }
            }
        }
        Ok(if bytes.is_empty() {
            LiveVideoResult::Nothing
        } else {
            LiveVideoResult::Encoded { key_frame, bytes }
        })
    }
}

fn format(subtype: GUID, width: u32, height: u32) -> windows::core::Result<IMFMediaType> {
    let pair = |first: u64, second: u64| first << 32 | second;
    // SAFETY: Sets plain values on a new object.
    unsafe {
        let format = MFCreateMediaType()?;
        format.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        format.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
        format.SetUINT64(&MF_MT_FRAME_SIZE, pair(width.into(), height.into()))?;
        format.SetUINT64(&MF_MT_FRAME_RATE, pair(PICTURES_PER_SECOND, 1))?;
        format.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        format.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        Ok(format)
    }
}
