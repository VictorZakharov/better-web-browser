//! Keeps appended video in playback order, each time covered once.
//!
//! A player that changes the quality appends media for a time that is already buffered. The new
//! frames replace the old ones.
//! <https://www.w3.org/TR/media-source-2/#sourcebuffer-coded-frame-processing>

use super::FragmentedVideoPlayback;
use crate::media_process::backend::fragmented_mp4::VideoTrack;

/// Neighbouring segments may overlap this much through rounding.
const ROUNDING_100NS: u64 = 10_000;

impl FragmentedVideoPlayback {
    /// Puts a segment in its place and returns the size of the segments that it replaced.
    pub(super) fn place(&mut self, next: VideoTrack) -> u64 {
        let (start, end) = (next.start_100ns(), next.duration_100ns());
        // A segment that is no longer decoded stays for seeking back. Its frames may be replaced,
        // too, but the one that is being decoded has given its frames to the decoder.
        let playing = self.active.is_some().then_some(self.current);
        // Media that continues a group of pictures belongs to the frames before it.
        let replaces = next.samples.first().is_some_and(|sample| sample.key_frame);
        let upcoming = self
            .position_100ns
            .is_none_or(|position| end > position.saturating_add(ROUNDING_100NS));

        let mut released = 0;
        let mut placed = Vec::with_capacity(self.segments.len() + 1);
        let mut current = self.segments.len();
        for (index, segment) in std::mem::take(&mut self.segments).into_iter().enumerate() {
            if index == self.current {
                current = placed.len();
            }
            if !replaces || !overlaps(&segment, start, end) {
                placed.push(segment);
            } else if playing == Some(index) {
                if upcoming && let Some(decoder) = self.active.as_mut() {
                    decoder.stop_before(start);
                }
                placed.push(segment);
            } else {
                released += cut(segment, start, end, &mut placed);
            }
        }
        self.current = current.min(placed.len());

        let mut index = placed.partition_point(|segment| segment.start_100ns() <= start);
        if upcoming {
            index = index.max(self.current + usize::from(playing.is_some()));
        } else {
            index = index.min(self.current);
            self.current += 1;
        }
        placed.insert(index.min(placed.len()), next);
        self.samples = placed.iter().map(|segment| segment.samples.len()).sum();
        self.segments = placed;
        released
    }
}

fn overlaps(segment: &VideoTrack, start: u64, end: u64) -> bool {
    segment.start_100ns().saturating_add(ROUNDING_100NS) < end
        && start.saturating_add(ROUNDING_100NS) < segment.duration_100ns()
}

/// Keeps the frames of `segment` before `start`, and those after `end` from a key frame on. Returns
/// the size of a segment that nothing is left of.
fn cut(mut segment: VideoTrack, start: u64, end: u64, kept: &mut Vec<VideoTrack>) -> u64 {
    let time = |timestamp: i64| timestamp.max(0) as u64;
    let after = segment
        .samples
        .iter()
        .position(|sample| {
            sample.key_frame && time(sample.timestamp_100ns).saturating_add(ROUNDING_100NS) >= end
        })
        .map(|index| segment.samples.split_off(index))
        .filter(|samples| !samples.is_empty());
    segment
        .samples
        .retain(|sample| time(sample.timestamp_100ns).saturating_add(ROUNDING_100NS) < start);
    let encoded_bytes = segment.encoded_bytes;
    let has_start = !segment.samples.is_empty();
    let rest = after.map(|samples| VideoTrack {
        samples,
        // Count the append once.
        encoded_bytes: if has_start { 0 } else { encoded_bytes },
        sequence_header: segment.sequence_header.clone(),
        ..segment
    });
    let released = if has_start || rest.is_some() {
        0
    } else {
        encoded_bytes as u64
    };
    if has_start {
        kept.push(segment);
    }
    kept.extend(rest);
    released
}
