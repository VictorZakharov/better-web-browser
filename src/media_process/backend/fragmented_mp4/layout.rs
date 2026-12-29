//! Where the parts of an appended fragmented MP4 begin.

use super::boxes;

#[derive(Clone, Copy, Debug)]
pub(in crate::media_process) struct FragmentLayout {
    pub(in crate::media_process) initialization_end: usize,
    pub(in crate::media_process) first_fragment: usize,
    pub(in crate::media_process) last_fragment: usize,
}

impl FragmentLayout {
    /// `None` unless movie fragments follow an initialization segment.
    pub(in crate::media_process) fn of(bytes: &[u8]) -> Option<Self> {
        let boxes = boxes::parse(bytes, 0).ok()?;
        let movie = boxes.iter().find(|entry| entry.kind == *b"moov")?;
        let mut fragments = boxes
            .iter()
            .filter(|entry| entry.kind == *b"moof" && entry.start > movie.start)
            .map(|entry| entry.start);
        let first_fragment = fragments.next()?;
        Some(Self {
            initialization_end: movie.start + movie.size,
            first_fragment,
            last_fragment: fragments.next_back().unwrap_or(first_fragment),
        })
    }
}
