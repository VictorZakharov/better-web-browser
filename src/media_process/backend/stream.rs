use crate::limits::{
    MAX_MEDIA_DECODED_SAMPLES, MAX_MEDIA_DECODED_SOURCE_BYTES, MAX_MEDIA_DURATION_100NS,
};
use windows::Win32::Media::MediaFoundation::{
    IMFSample, IMFSourceReader, MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR,
};

pub(super) struct StreamSummary {
    pub(super) samples: u32,
    pub(super) bytes: u64,
    pub(super) end_100ns: u64,
    pub(super) first_timestamp: Option<i64>,
    pub(super) last_timestamp: Option<i64>,
}

impl StreamSummary {
    /// Counts one decoded sample against every limit of the stream.
    fn add(
        &mut self,
        sample: &IMFSample,
        timestamp: i64,
        name: &str,
        max_sample_bytes: u64,
    ) -> Result<(), String> {
        if self
            .last_timestamp
            .is_some_and(|previous| timestamp < previous)
        {
            return Err(format!("decoded {name} timestamps are not monotonic"));
        }
        self.first_timestamp.get_or_insert(timestamp);
        self.last_timestamp = Some(timestamp);
        self.samples = self
            .samples
            .checked_add(1)
            .ok_or_else(|| format!("{name} sample count overflow"))?;
        if self.samples as usize > MAX_MEDIA_DECODED_SAMPLES {
            return Err(format!("{name} sample count exceeds worker limit"));
        }
        let length = unsafe { sample.GetTotalLength() }
            .map_err(|error| format!("measure decoded {name} sample: {error}"))?;
        if u64::from(length) > max_sample_bytes {
            return Err(format!("decoded {name} sample exceeds worker limit"));
        }
        self.bytes = self
            .bytes
            .checked_add(u64::from(length))
            .ok_or_else(|| format!("{name} byte count overflow"))?;
        if self.bytes > MAX_MEDIA_DECODED_SOURCE_BYTES {
            return Err(format!("decoded {name} bytes exceed worker limit"));
        }
        let duration = unsafe { sample.GetSampleDuration() }.unwrap_or(0).max(0) as u64;
        let end = timestamp.saturating_add(duration as i64).max(0) as u64;
        self.end_100ns = self.end_100ns.max(end);
        if self.end_100ns > MAX_MEDIA_DURATION_100NS {
            return Err(format!("decoded {name} duration exceeds worker limit"));
        }
        Ok(())
    }
}

pub(super) fn read_stream(
    reader: &IMFSourceReader,
    stream: u32,
    name: &str,
    max_sample_bytes: u64,
) -> Result<StreamSummary, String> {
    let mut summary = StreamSummary {
        samples: 0,
        bytes: 0,
        end_100ns: 0,
        first_timestamp: None,
        last_timestamp: None,
    };
    loop {
        let mut flags = 0_u32;
        let mut timestamp = 0_i64;
        let mut sample = None;
        unsafe {
            reader
                .ReadSample(
                    stream,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut timestamp),
                    Some(&mut sample),
                )
                .map_err(|error| format!("decode {name} sample: {error}"))?;
        }
        if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
            return Err(format!("Media Foundation reported a {name} stream error"));
        }
        if let Some(sample) = sample {
            summary.add(&sample, timestamp, name, max_sample_bytes)?;
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            break;
        }
    }
    Ok(summary)
}

pub(super) fn copy_sample(sample: &IMFSample, name: &str, maximum: u64) -> Result<Vec<u8>, String> {
    let buffer = unsafe { sample.ConvertToContiguousBuffer() }
        .map_err(|error| format!("coalesce decoded {name} sample: {error}"))?;
    let mut pointer = std::ptr::null_mut();
    let mut maximum_length = 0_u32;
    let mut current_length = 0_u32;
    unsafe {
        buffer
            .Lock(
                &mut pointer,
                Some(&mut maximum_length),
                Some(&mut current_length),
            )
            .map_err(|error| format!("lock decoded {name} sample: {error}"))?;
    }
    let copied = if current_length > maximum_length
        || u64::from(current_length) > maximum
        || (current_length != 0 && pointer.is_null())
    {
        Err(format!("decoded {name} sample buffer is invalid"))
    } else if current_length == 0 {
        Ok(Vec::new())
    } else {
        Ok(unsafe { std::slice::from_raw_parts(pointer, current_length as usize) }.to_vec())
    };
    let unlocked = unsafe { buffer.Unlock() }
        .map_err(|error| format!("unlock decoded {name} sample: {error}"));
    match (copied, unlocked) {
        (Ok(bytes), Ok(())) => Ok(bytes),
        (Err(error), _) | (_, Err(error)) => Err(error),
    }
}
