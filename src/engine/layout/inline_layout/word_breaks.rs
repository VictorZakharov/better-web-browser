//! Breaks inside a word that is too long for its line, as `word-break` and `overflow-wrap` allow.
//! https://drafts.csswg.org/css-text-3/#overflow-wrap-property
use super::*;

/// Where the lines of a text may break besides its spaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::engine::layout) enum WordBreaks {
    Never,
    /// Inside a word that no line can hold. The min-content width ignores these breaks.
    LongWords,
    /// The same breaks, which the min-content width counts.
    Anywhere,
    /// Between any two characters.
    All,
}

impl WordBreaks {
    pub(in crate::engine::layout) fn of(style: &ComputedStyle) -> Self {
        if !style.white_space.wraps() {
            Self::Never
        } else if style.word_break == WordBreak::BreakAll {
            Self::All
        } else if style.word_break == WordBreak::BreakWord
            || style.overflow_wrap == OverflowWrap::Anywhere
        {
            Self::Anywhere
        } else if style.overflow_wrap == OverflowWrap::BreakWord {
            Self::LongWords
        } else {
            Self::Never
        }
    }
}

/// A word that can be broken between its character clusters.
pub(super) struct BreakableWord<'a> {
    /// The word on a line of its own: it takes the rest of the word after each break.
    rest: MeasuredAtom<'a>,
    /// Each remaining cluster's end in the rest's original text, and its width, last first.
    clusters: Vec<(usize, f32)>,
}

impl<'a> BreakableWord<'a> {
    /// The part of the word that fits in `available`, which is the whole rest at the end.
    /// `None` when not even one cluster fits. A line that is `empty` always takes one.
    pub(super) fn take(&mut self, available: f32, empty: bool) -> Option<MeasuredAtom<'a>> {
        let start = self.rest.text_start;
        let (mut end, mut width) = (start, 0.0);
        while let Some(&(cluster_end, advance)) = self.clusters.last() {
            let first = end == start && empty;
            if !first && width + advance > available + 1.0 / 64.0 {
                break;
            }
            (end, width) = (cluster_end, width + advance);
            self.clusters.pop();
        }
        if end == start {
            return None;
        }
        let text = self.rest.text?;
        let (taken, rest) = text.split_at_checked(end - start)?;
        self.rest.text = Some(rest);
        self.rest.text_start = end;
        Some(MeasuredAtom {
            text: Some(taken),
            text_start: start,
            width,
            ..self.rest
        })
    }

    pub(super) fn is_used_up(&self) -> bool {
        self.clusters.is_empty()
    }
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    /// The clusters of `measured`, if its line may break inside it.
    pub(super) fn breakable_word<'a>(
        &mut self,
        measured: &MeasuredAtom<'a>,
    ) -> Option<BreakableWord<'a>> {
        let (InlineAtom::Text { font, breaks, .. }, Some(text)) = (measured.atom, measured.text)
        else {
            return None;
        };
        if *breaks == WordBreaks::Never {
            return None;
        }
        let geometry = self.measurer.text_geometry(text, font);
        // Clusters come in source order with UTF-16 offsets.
        let mut clusters = Vec::with_capacity(geometry.clusters.len());
        let (mut unit, mut characters) = (0, text.char_indices());
        for cluster in geometry.clusters.iter() {
            let mut end = text.len();
            while unit < cluster.end {
                unit += characters.next()?.1.len_utf16() as u32;
                end = characters.offset();
            }
            clusters.push((measured.text_start + end, cluster.rect.width));
        }
        clusters.reverse();
        (!clusters.is_empty()).then_some(BreakableWord {
            rest: *measured,
            clusters,
        })
    }

    /// The width that a line needs for `atom` to begin on it, where that is less than all of
    /// it: the space before the word and its first character.
    pub(super) fn leading_width(&mut self, atom: &InlineAtom) -> Option<f32> {
        let InlineAtom::Text {
            text,
            font,
            breaks: WordBreaks::All,
            ..
        } = atom
        else {
            return None;
        };
        let end = text
            .char_indices()
            .find(|(_, ch)| *ch != ' ')
            .map_or(text.len(), |(start, ch)| start + ch.len_utf8());
        Some(self.measurer.measure(&text[..end], font).0)
    }

    /// The widest part of `atom` that no line may break, when it can break inside words.
    pub(in crate::engine::layout) fn widest_cluster(&mut self, atom: &InlineAtom) -> Option<f32> {
        let InlineAtom::Text {
            text,
            font,
            breaks: WordBreaks::Anywhere | WordBreaks::All,
            ..
        } = atom
        else {
            return None;
        };
        let mut characters = text.trim_start_matches(' ').chars().collect::<Vec<_>>();
        characters.sort_unstable();
        characters.dedup();
        characters
            .into_iter()
            .map(|ch| self.measurer.measure(ch.encode_utf8(&mut [0; 4]), font).0)
            .reduce(f32::max)
    }
}

#[cfg(test)]
mod tests;
