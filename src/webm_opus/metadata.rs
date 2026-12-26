//! Preserve the timing fields currently omitted by the upstream packet API.
//! Lacing itself remains Symphonia's responsibility; the fixed prefix only
//! supplies a frame count, track number, and block timestamp for accounting.

use super::{elements::*, header};
use crate::encoded_audio::{Budget, webm};

pub(super) struct Metadata {
    pub(super) head: header::Header,
    pub(super) number: u32,
    pub(super) scale_ns: u64,
    pub(super) blocks: Vec<Block>,
    pub(super) unknown_segment: bool,
    pub(super) unknown_cluster: bool,
}

pub(super) struct Block {
    pub(super) time_ticks: i128,
    pub(super) frames: usize,
    pub(super) padding_ns: i64,
    laced: bool,
}

struct Track {
    head: header::Header,
    number: u32,
    lacing: bool,
}

pub(super) fn codec_id(bytes: &[u8]) -> Result<&[u8], String> {
    let mut result = None;
    let mut budget = Budget::new(None);
    children(bytes, &mut budget, |element, budget| {
        if element.id == SEGMENT {
            children(element.data, budget, |element, budget| {
                if element.id == TRACKS {
                    children(element.data, budget, |element, budget| {
                        if element.id == TRACK {
                            children(element.data, budget, |element, _| {
                                if element.id == 0x86 {
                                    unique(&mut result, element.data, "CodecID")?;
                                }
                                Ok(())
                            })?;
                        }
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
        }
        Ok(())
    })?;
    result.ok_or_else(|| "WebM has no CodecID".into())
}

pub(super) fn inspect(bytes: &[u8], budget: &mut Budget<'_>) -> Result<Metadata, String> {
    webm::validate_profile(bytes, budget, true)?;
    let mut scan = Scan::default();
    children(bytes, budget, |element, budget| {
        if element.id != SEGMENT {
            return Ok(());
        }
        scan.unknown_segment = element.unknown_size;
        children(element.data, budget, |element, budget| {
            scan.segment_element(element, budget)
        })
    })?;
    let Scan {
        track,
        scale,
        blocks,
        unknown_segment,
        unknown_cluster,
    } = scan;
    let Track {
        head,
        number,
        lacing,
    } = track.ok_or("WebM Opus has no complete track")?;
    // FlagLacing forbids the flags themselves, including a one-frame lace.
    // Demuxing a legal packet does not authorize contradictory track metadata.
    if !lacing && blocks.iter().any(|block| block.laced) {
        return Err("WebM Opus Block contradicts disabled FlagLacing".into());
    }
    let scale_ns = scale.unwrap_or(1_000_000);
    if scale_ns == 0 || scale_ns > 1_000_000_000 {
        return Err("WebM Opus TimestampScale is outside the admitted timeline".into());
    }
    Ok(Metadata {
        head,
        number,
        scale_ns,
        blocks,
        unknown_segment,
        unknown_cluster,
    })
}

/// Segment content that the admission checks need.
#[derive(Default)]
struct Scan {
    track: Option<Track>,
    scale: Option<u64>,
    blocks: Vec<Block>,
    unknown_segment: bool,
    unknown_cluster: bool,
}

impl Scan {
    fn segment_element(
        &mut self,
        element: Element<'_>,
        budget: &mut Budget<'_>,
    ) -> Result<(), String> {
        match element.id {
            INFO => children(element.data, budget, |element, _| {
                if element.id == 0x002a_d7b1 {
                    unique(&mut self.scale, webm::uint(element.data)?, "TimestampScale")?;
                }
                Ok(())
            }),
            TRACKS => children(element.data, budget, |element, budget| {
                if element.id == TRACK {
                    unique(
                        &mut self.track,
                        read_track(element.data, budget)?,
                        "TrackEntry",
                    )?;
                }
                Ok(())
            }),
            CLUSTER => {
                self.unknown_cluster |= element.unknown_size;
                read_cluster(element.data, budget, &mut self.blocks)
            }
            _ => Ok(()),
        }
    }
}

/// The TrackEntry fields that an Opus track may set. Each may appear once.
#[derive(Default)]
struct TrackFields {
    head: Option<header::Header>,
    number: Option<u64>,
    delay: Option<u64>,
    preroll: Option<u64>,
    channels: Option<u64>,
    sampling: Option<f64>,
    lacing: Option<u64>,
    scale: Option<f64>,
    offset: Option<i64>,
    output: Option<f64>,
    emphasis: Option<u64>,
}

fn read_track(bytes: &[u8], budget: &mut Budget<'_>) -> Result<Track, String> {
    let mut fields = TrackFields::default();
    children(bytes, budget, |element, budget| match element.id {
        0x9c | 0x0023_314f | 0x537f => fields.presentation_element(element),
        0xe1 => children(element.data, budget, |element, _| {
            fields.audio_element(element)
        }),
        _ => fields.codec_element(element),
    })?;
    fields.reject_transforms()?;
    fields.into_track()
}

impl TrackFields {
    fn codec_element(&mut self, element: Element<'_>) -> Result<(), String> {
        let data = element.data;
        match element.id {
            0x63a2 => unique(&mut self.head, header::read(data)?, "CodecPrivate"),
            0xd7 => unique(&mut self.number, webm::uint(data)?, "TrackNumber"),
            0x56aa => unique(&mut self.delay, webm::uint(data)?, "CodecDelay"),
            0x56bb => unique(&mut self.preroll, webm::uint(data)?, "SeekPreRoll"),
            _ => Ok(()),
        }
    }

    fn presentation_element(&mut self, element: Element<'_>) -> Result<(), String> {
        let data = element.data;
        match element.id {
            0x9c => unique(&mut self.lacing, unsigned_default(data, 1)?, "FlagLacing"),
            0x0023_314f => {
                let scale = if data.is_empty() { 1.0 } else { float(data)? };
                unique(&mut self.scale, scale, "TrackTimestampScale")
            }
            0x537f => {
                let offset = if data.is_empty() { 0 } else { signed(data)? };
                unique(&mut self.offset, offset, "TrackOffset")
            }
            _ => Ok(()),
        }
    }

    fn audio_element(&mut self, element: Element<'_>) -> Result<(), String> {
        let data = element.data;
        match element.id {
            0x9f => unique(&mut self.channels, webm::uint(data)?, "Channels"),
            0xb5 => unique(&mut self.sampling, float(data)?, "SamplingFrequency"),
            0x78b5 => unique(&mut self.output, float(data)?, "OutputSamplingFrequency"),
            0x52f1 => unique(&mut self.emphasis, unsigned_default(data, 0)?, "Emphasis"),
            _ => Ok(()),
        }
    }

    /// These transforms cannot be ignored without altering presentation. The
    /// bounded profile supports their neutral defaults, not silent normalization.
    fn reject_transforms(&self) -> Result<(), String> {
        if self.lacing.is_some_and(|value| value > 1) {
            return Err("WebM Opus FlagLacing must be zero or one".into());
        }
        if self.scale.is_some_and(|value| value != 1.0) {
            return Err("WebM Opus scaled TrackTimestampScale is unsupported".into());
        }
        if self.offset.is_some_and(|value| value != 0) {
            return Err("WebM Opus nonzero TrackOffset is unsupported".into());
        }
        if self.output.is_some_and(|value| value != 48_000.0) {
            return Err("WebM Opus output sampling frequency is unsupported".into());
        }
        if self.emphasis.is_some_and(|value| value != 0) {
            return Err("WebM Opus audio Emphasis is unsupported".into());
        }
        Ok(())
    }

    fn into_track(self) -> Result<Track, String> {
        let head = self.head.ok_or("WebM Opus CodecPrivate is missing")?;
        let number = self
            .number
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n != 0)
            .ok_or("WebM Opus TrackNumber is missing or invalid")?;
        if self.channels.unwrap_or(1) != u64::from(head.channels) {
            return Err("WebM Opus Channels disagrees with OpusHead".into());
        }
        let sampling = self.sampling.unwrap_or(8_000.0);
        if !sampling.is_finite() || sampling <= 0.0 || sampling != f64::from(head.input_rate) {
            return Err("WebM Opus SamplingFrequency disagrees with OpusHead".into());
        }
        // Matroska A_OPUS mapping mandates CodecDelay derived from 48 kHz pre-skip.
        // Integer nanoseconds may be rounded either way by conforming writers.
        let expected = u64::from(head.pre_skip) * 1_000_000_000 / 48_000;
        if self.delay.is_none_or(|value| value.abs_diff(expected) > 1) {
            return Err("WebM Opus CodecDelay is missing or disagrees with pre-skip".into());
        }
        if self.preroll.is_some_and(|value| value > 1_000_000_000) {
            return Err("WebM Opus SeekPreRoll exceeds the admitted bound".into());
        }
        // Exact seeks replay from the beginning, thereby retaining all codec history
        // (including the recommended 80ms pre-roll) instead of skipping raw packets.
        Ok(Track {
            head,
            number,
            lacing: self.lacing.unwrap_or(1) != 0,
        })
    }
}

fn unsigned_default(bytes: &[u8], default: u64) -> Result<u64, String> {
    if bytes.is_empty() {
        Ok(default)
    } else {
        webm::uint(bytes)
    }
}

fn read_cluster(
    bytes: &[u8],
    budget: &mut Budget<'_>,
    blocks: &mut Vec<Block>,
) -> Result<(), String> {
    let mut timestamp = None;
    children(bytes, budget, |element, budget| match element.id {
        0xe7 => unique(
            &mut timestamp,
            webm::uint(element.data)?,
            "Cluster Timestamp",
        ),
        0xa3 => add_block(element.data, timestamp, 0, blocks),
        0xa0 => read_block_group(element.data, timestamp, budget, blocks),
        _ => Ok(()),
    })
}

fn read_block_group(
    bytes: &[u8],
    timestamp: Option<u64>,
    budget: &mut Budget<'_>,
    blocks: &mut Vec<Block>,
) -> Result<(), String> {
    let (mut block, mut padding) = (None, None);
    children(bytes, budget, |element, _| match element.id {
        0xa1 => unique(&mut block, element.data, "Block"),
        0x75a2 => unique(&mut padding, signed(element.data)?, "DiscardPadding"),
        // Reconfiguration/encryption cannot mutate admitted decoder state.
        0xa4 | 0x75a1 => Err("WebM Opus Block additions/state are unsupported".into()),
        _ => Ok(()),
    })?;
    add_block(
        block.ok_or("WebM Opus BlockGroup has no Block")?,
        timestamp,
        padding.unwrap_or(0),
        blocks,
    )
}

fn add_block(
    bytes: &[u8],
    timestamp: Option<u64>,
    padding_ns: i64,
    blocks: &mut Vec<Block>,
) -> Result<(), String> {
    if blocks.len() >= 16_384 {
        return Err("WebM Opus block count exceeds admission limit".into());
    }
    let (_, width) = webm::vint(bytes, false)?;
    let prefix = bytes
        .get(width..width + 3)
        .ok_or("WebM Opus Block prefix is truncated")?;
    let relative = i16::from_be_bytes([prefix[0], prefix[1]]);
    let frames = if prefix[2] & 6 == 0 {
        1
    } else {
        usize::from(
            *bytes
                .get(width + 3)
                .ok_or("WebM Opus lace count is missing")?,
        ) + 1
    };
    blocks.push(Block {
        time_ticks: i128::from(timestamp.ok_or("WebM Opus Cluster has no Timestamp")?)
            + i128::from(relative),
        frames,
        padding_ns,
        laced: prefix[2] & 6 != 0,
    });
    Ok(())
}
