use super::boxes::{self, BoxView};
use super::init::{Metadata, SampleDefaults};
use super::{VideoSample, add_signed, scale, scale_signed};
use crate::limits::MAX_MEDIA_DECODED_SAMPLES;

/// The bytes of a sample at `cursor`, and the position after it.
fn sample_bytes(source: &[u8], cursor: u64, size: u32) -> Result<(&[u8], u64), String> {
    let end = cursor
        .checked_add(size as u64)
        .ok_or("H.264 sample offset overflowed")?;
    let start = usize::try_from(cursor).map_err(|_| "H.264 sample start is not representable")?;
    let end_index = usize::try_from(end).map_err(|_| "H.264 sample end is not representable")?;
    if end_index > source.len() || start >= end_index {
        return Err("H.264 sample points outside fragmented MP4".into());
    }
    Ok((&source[start..end_index], end))
}

/// Appends one sample and returns the decode time and the position of the next one.
fn append_sample(
    source: &[u8],
    sample: RunSample,
    (decode_time, cursor): (u64, u64),
    timescale: u32,
    output: &mut Vec<VideoSample>,
) -> Result<(u64, u64), String> {
    let (bytes, end) = sample_bytes(source, cursor, sample.size)?;
    let presentation = add_signed(decode_time, sample.composition_offset)?;
    let timestamp_100ns = scale_signed(presentation, timescale)?;
    let presentation_end = presentation
        .checked_add(u64::from(sample.duration))
        .ok_or("H.264 presentation end overflowed")?;
    // Round shared boundaries once. Separately truncating start and duration
    // invents 100 ns gaps in contiguous tracks (for example, 30 fps video).
    let duration_100ns = scale(presentation_end, timescale)? - timestamp_100ns as u64;
    output.push(VideoSample {
        bytes: bytes.to_vec(),
        timestamp_100ns,
        duration_100ns,
        key_frame: sample.flags & 0x0001_0000 == 0,
    });
    let decode_time = decode_time
        .checked_add(sample.duration as u64)
        .ok_or("H.264 decode time overflowed")?;
    Ok((decode_time, end))
}

/// Appends the samples of every run in one track fragment.
fn append_runs(
    source: &[u8],
    children: &[BoxView<'_>],
    header: &TrackFragmentHeader,
    fragment_start: usize,
    timescale: u32,
    output: &mut Vec<VideoSample>,
) -> Result<(), String> {
    let tfdt = children
        .iter()
        .find(|entry| entry.kind == *b"tfdt")
        .ok_or("H.264 fragment has no decode time")?;
    let mut decode_time = parse_tfdt(tfdt.payload)?;
    let mut data_cursor = None;
    for trun in children.iter().filter(|entry| entry.kind == *b"trun") {
        let run = parse_trun(trun.payload, header.defaults)?;
        if let Some(offset) = run.data_offset {
            let base = header.base_data_offset.unwrap_or(fragment_start as u64);
            data_cursor = Some(add_signed(base, offset)?);
        }
        let mut cursor = data_cursor.ok_or("H.264 fragment has no sample data offset")?;
        for sample in run.samples {
            (decode_time, cursor) =
                append_sample(source, sample, (decode_time, cursor), timescale, output)?;
        }
        data_cursor = Some(cursor);
    }
    Ok(())
}

pub(super) fn parse(
    source: &[u8],
    moof: BoxView<'_>,
    metadata: &Metadata,
    output: &mut Vec<VideoSample>,
) -> Result<(), String> {
    for traf in boxes::parse(moof.payload, moof.start + moof.header)?
        .into_iter()
        .filter(|entry| entry.kind == *b"traf")
    {
        let children = boxes::parse(traf.payload, traf.start + traf.header)?;
        let Some(tfhd) = children.iter().find(|entry| entry.kind == *b"tfhd") else {
            continue;
        };
        let header = parse_tfhd(tfhd.payload, metadata.defaults)?;
        if header.track_id != metadata.track_id {
            continue;
        }
        append_runs(
            source,
            &children,
            &header,
            moof.start,
            metadata.timescale,
            output,
        )?;
    }
    Ok(())
}

struct TrackFragmentHeader {
    track_id: u32,
    base_data_offset: Option<u64>,
    defaults: SampleDefaults,
}

fn parse_tfhd(payload: &[u8], mut defaults: SampleDefaults) -> Result<TrackFragmentHeader, String> {
    if payload.len() < 8 {
        return Err("track-fragment header is truncated".into());
    }
    let flags = boxes::flags(payload)?;
    let track_id = boxes::u32_at(payload, 4)?;
    let mut offset = 8;
    let base_data_offset = if flags & 0x000001 != 0 {
        let value = boxes::u64_at(payload, offset)?;
        offset += 8;
        Some(value)
    } else {
        None
    };
    if flags & 0x000002 != 0 {
        offset += 4;
    }
    if flags & 0x000008 != 0 {
        defaults.duration = boxes::u32_at(payload, offset)?;
        offset += 4;
    }
    if flags & 0x000010 != 0 {
        defaults.size = boxes::u32_at(payload, offset)?;
        offset += 4;
    }
    if flags & 0x000020 != 0 {
        defaults.flags = boxes::u32_at(payload, offset)?;
    }
    Ok(TrackFragmentHeader {
        track_id,
        base_data_offset,
        defaults,
    })
}

struct TrackRun {
    data_offset: Option<i64>,
    samples: Vec<RunSample>,
}

struct RunSample {
    duration: u32,
    size: u32,
    flags: u32,
    composition_offset: i64,
}

impl RunSample {
    /// Reads the fields that `flags` announces and takes the others from `defaults`.
    fn read(
        payload: &[u8],
        offset: &mut usize,
        version: u8,
        flags: u32,
        defaults: SampleDefaults,
    ) -> Result<Self, String> {
        let duration = optional_u32(payload, offset, flags & 0x000100 != 0, defaults.duration)?;
        let size = optional_u32(payload, offset, flags & 0x000200 != 0, defaults.size)?;
        let sample_flags = optional_u32(payload, offset, flags & 0x000400 != 0, defaults.flags)?;
        let raw = optional_u32(payload, offset, flags & 0x000800 != 0, 0)?;
        let composition_offset = if version == 0 {
            i64::from(raw)
        } else {
            i64::from(raw as i32)
        };
        if duration == 0 || size == 0 {
            return Err("track run has a zero-sized or zero-duration sample".into());
        }
        Ok(Self {
            duration,
            size,
            flags: sample_flags,
            composition_offset,
        })
    }
}

fn parse_trun(payload: &[u8], defaults: SampleDefaults) -> Result<TrackRun, String> {
    if payload.len() < 8 {
        return Err("track run is truncated".into());
    }
    let version = payload[0];
    let flags = boxes::flags(payload)?;
    let count = boxes::u32_at(payload, 4)? as usize;
    if count == 0 || count > MAX_MEDIA_DECODED_SAMPLES {
        return Err("track-run sample count exceeds worker limits".into());
    }
    let mut offset = 8;
    let has_offset = flags & 0x000001 != 0;
    let relative = optional_u32(payload, &mut offset, has_offset, 0)?;
    let data_offset = has_offset.then_some(relative as i32 as i64);
    let first = SampleDefaults {
        flags: optional_u32(payload, &mut offset, flags & 0x000004 != 0, defaults.flags)?,
        ..defaults
    };
    let mut samples = Vec::with_capacity(count);
    for index in 0..count {
        let defaults = if index == 0 { first } else { defaults };
        samples.push(RunSample::read(
            payload,
            &mut offset,
            version,
            flags,
            defaults,
        )?);
    }
    Ok(TrackRun {
        data_offset,
        samples,
    })
}

fn parse_tfdt(payload: &[u8]) -> Result<u64, String> {
    if payload.is_empty() {
        return Err("fragment decode time is truncated".into());
    }
    if payload[0] == 1 {
        boxes::u64_at(payload, 4)
    } else {
        Ok(u64::from(boxes::u32_at(payload, 4)?))
    }
}

fn optional_u32(
    bytes: &[u8],
    offset: &mut usize,
    present: bool,
    default: u32,
) -> Result<u32, String> {
    if !present {
        return Ok(default);
    }
    let value = boxes::u32_at(bytes, *offset)?;
    *offset += 4;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_explicit_track_run_fields() {
        let payload = [
            0, 0, 0x0f, 0x01, // data offset plus every per-sample field
            0, 0, 0, 1, // one sample
            0, 0, 0, 32, // data offset
            0, 0, 3, 0xe8, // duration
            0, 0, 0, 5, // size
            0, 0, 0, 0, // flags
            0, 0, 0, 2, // composition offset
        ];
        let run = parse_trun(&payload, SampleDefaults::default()).unwrap();
        assert_eq!(run.data_offset, Some(32));
        assert_eq!(run.samples[0].duration, 1_000);
        assert_eq!(run.samples[0].size, 5);
        assert_eq!(run.samples[0].composition_offset, 2);
    }
}
