//! Appended audio in playback order.
//!
//! An AAC frame overlaps the one before it, so a decoder that starts at each append leaves a break
//! in the sound. Some players append single frames. Neighbouring appends therefore share a decoder,
//! which opens only when playback reaches them and starts with the end of the append before.

use super::super::super::backend::{AudioDecoder, AudioTrackReport, FragmentLayout};

/// How much appended audio one decoder may cover.
const MAX_RUN_100NS: u64 = 20_000_000;
/// Two appends are neighbours when they are this close, just under one AAC frame: live streams
/// restart their timestamps a few milliseconds off although the sound continues.
const JOIN_TOLERANCE_100NS: u64 = 200_000;
/// Neighbouring appends may overlap this much through rounding.
const ROUNDING_100NS: u64 = 10_000;
/// Decoding a longer fragment only for its last frame could make the output wait.
const MAX_LEAD_IN_BYTES: usize = 32 * 1024;

pub(super) struct AudioDecoderQueue {
    segments: Vec<AudioSegment>,
    /// The first segment that the open decoder covers.
    current: usize,
    /// The first segment that no decoder has read yet.
    next: usize,
    open: Option<AudioDecoder>,
    /// The end of the sound that has had a decoder since the last seek.
    decoded_100ns: u64,
    codec: crate::media_protocol::MediaCodecFamily,
    sample_rate: u32,
    channels: u16,
}

struct AudioSegment {
    bytes: Vec<u8>,
    layout: Option<FragmentLayout>,
    samples: u32,
    start_100ns: u64,
    end_100ns: u64,
}

impl AudioSegment {
    fn initialization(&self) -> Option<&[u8]> {
        Some(&self.bytes[..self.layout?.initialization_end])
    }

    /// Whether one decoder can continue from `self` into `next`.
    fn joins(&self, next: &Self) -> bool {
        self.initialization().is_some()
            && self.initialization() == next.initialization()
            && self.end_100ns.abs_diff(next.start_100ns) <= JOIN_TOLERANCE_100NS
    }

    fn fragments(&self) -> &[u8] {
        self.layout
            .map_or(&[], |layout| &self.bytes[layout.first_fragment..])
    }

    fn lead_in(&self) -> Option<&[u8]> {
        self.layout
            .map(|layout| &self.bytes[layout.last_fragment..])
            .filter(|bytes| bytes.len() <= MAX_LEAD_IN_BYTES)
    }
}

impl AudioDecoderQueue {
    pub(super) fn new(bytes: Vec<u8>, report: AudioTrackReport) -> Result<Self, String> {
        let mut queue = Self {
            segments: Vec::new(),
            current: 0,
            next: 0,
            open: None,
            decoded_100ns: 0,
            codec: report.audio_codec,
            sample_rate: report.audio_sample_rate,
            channels: report.audio_channels,
        };
        queue.append(bytes, report)?;
        queue.open_next()?;
        Ok(queue)
    }

    /// Adds sound in playback order. It replaces the segments for the same time that no decoder has
    /// read yet; returns their size.
    pub(super) fn append(
        &mut self,
        bytes: Vec<u8>,
        report: AudioTrackReport,
    ) -> Result<u64, String> {
        if report.audio_codec != self.codec
            || report.audio_sample_rate != self.sample_rate
            || report.audio_channels != self.channels
        {
            return Err("incremental audio format changed".into());
        }
        let segment = AudioSegment {
            layout: FragmentLayout::of(&bytes),
            bytes,
            samples: report.audio_samples,
            start_100ns: report.audio_first_timestamp_100ns.max(0) as u64,
            end_100ns: report.duration_100ns,
        };
        Ok(self.place(segment))
    }

    fn place(&mut self, segment: AudioSegment) -> u64 {
        let pending = self.segments.split_off(self.next);
        let (replaced, pending): (Vec<_>, Vec<_>) = pending.into_iter().partition(|old| {
            segment.start_100ns <= old.start_100ns.saturating_add(ROUNDING_100NS)
                && old.end_100ns <= segment.end_100ns.saturating_add(ROUNDING_100NS)
        });
        self.segments.extend(pending);
        let index = self
            .segments
            .partition_point(|old| old.start_100ns <= segment.start_100ns);
        if segment.end_100ns > self.decoded_100ns.saturating_add(ROUNDING_100NS) {
            self.segments.insert(index.max(self.next), segment);
        } else {
            // Sound for a time that has passed is only for seeking back.
            self.segments.insert(index.min(self.current), segment);
            self.current += 1;
            self.next += 1;
        }
        replaced.iter().map(|old| old.bytes.len() as u64).sum()
    }

    /// Drops the segments that were played and end before `position_100ns`. Returns their size.
    pub(super) fn release_before(&mut self, position_100ns: u64) -> u64 {
        let played = self.segments[..self.current]
            .iter()
            .take_while(|segment| segment.end_100ns <= position_100ns)
            .count();
        self.current -= played;
        self.next -= played;
        self.segments
            .drain(..played)
            .map(|segment| segment.bytes.len() as u64)
            .sum()
    }

    pub(super) const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub(super) const fn channels(&self) -> u16 {
        self.channels
    }

    pub(super) fn next_sample(&mut self) -> Result<Option<Vec<u8>>, String> {
        loop {
            if let Some(decoder) = self.open.as_mut() {
                if let Some(sample) = decoder.next_sample()? {
                    return Ok(Some(sample));
                }
                self.open = None;
            }
            if !self.open_next()? {
                return Ok(None);
            }
        }
    }

    pub(super) fn seek(&mut self, position_100ns: u64) -> Result<(), String> {
        self.next = self
            .segments
            .iter()
            .position(|segment| (segment.start_100ns..segment.end_100ns).contains(&position_100ns))
            .unwrap_or_else(|| self.segments.len().saturating_sub(1));
        self.open = None;
        self.decoded_100ns = 0;
        self.open_next()?;
        match self.open.as_mut() {
            Some(decoder) => decoder.seek(position_100ns),
            None => Ok(()),
        }
    }

    /// Opens a decoder for the next segment and the neighbours that already follow it.
    fn open_next(&mut self) -> Result<bool, String> {
        // An older append can hold sound beyond the end of the one that replaced its beginning.
        while self.segments.get(self.next).is_some_and(|segment| {
            segment.end_100ns <= self.decoded_100ns.saturating_add(ROUNDING_100NS)
        }) {
            self.next += 1;
        }
        let first = self.next;
        let Some(segment) = self.segments.get(first) else {
            return Ok(false);
        };
        let mut end = first + 1;
        while self.segments.get(end).is_some_and(|next| {
            self.segments[end - 1].joins(next)
                && next.end_100ns.saturating_sub(segment.start_100ns) <= MAX_RUN_100NS
        }) {
            end += 1;
        }
        let previous = first
            .checked_sub(1)
            .map(|index| &self.segments[index])
            .filter(|previous| previous.joins(segment));
        let lead_in = previous.and_then(AudioSegment::lead_in);

        let run = &self.segments[first..end];
        let mut samples = run.iter().map(|segment| segment.samples).sum::<u32>();
        let mut decoder = if run.len() == 1 && lead_in.is_none() {
            self.decoder(&segment.bytes, samples)?
        } else {
            samples += previous.map_or(0, |previous| previous.samples);
            let mut bytes = segment.initialization().unwrap_or_default().to_vec();
            bytes.extend_from_slice(lead_in.unwrap_or_default());
            for segment in run {
                bytes.extend_from_slice(segment.fragments());
            }
            self.decoder(&bytes, samples)?
        };
        let repeated =
            segment.start_100ns.saturating_add(JOIN_TOLERANCE_100NS) < self.decoded_100ns;
        if repeated {
            decoder.discard_before(self.decoded_100ns);
        } else if lead_in.is_some() {
            decoder.discard_before(segment.start_100ns);
        }
        self.decoded_100ns = run
            .last()
            .map_or(0, |last| last.end_100ns)
            .max(self.decoded_100ns);
        self.open = Some(decoder);
        self.current = first;
        self.next = end;
        Ok(true)
    }

    fn decoder(&self, bytes: &[u8], samples: u32) -> Result<AudioDecoder, String> {
        AudioDecoder::open(bytes, self.codec, samples, self.sample_rate, self.channels)
    }
}

#[cfg(test)]
#[path = "queue_tests.rs"]
mod tests;
