//! Breaks inside a word, as `word-break`, `overflow-wrap` and the word's own script allow.
//! https://drafts.csswg.org/css-text-3/#overflow-wrap-property
use super::*;
use unicode_segmentation::UnicodeSegmentation;

mod wide_text;

/// Where the lines of a text may break besides its spaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::engine::layout) struct WordBreaks {
    ordinary: Ordinary,
    overlong: Overlong,
}

/// Breaks that a line takes as soon as the rest of the word does not fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ordinary {
    Never,
    /// Beside wide characters: Chinese, Japanese, Korean and emoji.
    Wide,
    /// The same, but not between letters.
    WidePunctuation,
    /// Between any two characters.
    All,
}

/// Breaks inside a part that no line can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Overlong {
    Never,
    /// Anywhere. The min-content width ignores these breaks.
    Broken,
    /// The same breaks, which the min-content width counts.
    BrokenInMinimum,
}

/// What a text without its possible breaks needs, for the min-content width.
pub(in crate::engine::layout) struct MinimumParts {
    pub(in crate::engine::layout) first: f32,
    pub(in crate::engine::layout) widest: f32,
    pub(in crate::engine::layout) last: f32,
    /// The text can also break from what is before it.
    pub(in crate::engine::layout) starts_apart: bool,
}

impl WordBreaks {
    pub(in crate::engine::layout) const NEVER: Self = Self {
        ordinary: Ordinary::Never,
        overlong: Overlong::Never,
    };

    pub(in crate::engine::layout) fn of(style: &ComputedStyle) -> Self {
        if !style.white_space.wraps() {
            return Self::NEVER;
        }
        Self {
            ordinary: match style.word_break {
                WordBreak::BreakAll => Ordinary::All,
                WordBreak::KeepAll => Ordinary::WidePunctuation,
                WordBreak::Normal | WordBreak::BreakWord => Ordinary::Wide,
            },
            overlong: if style.word_break == WordBreak::BreakWord
                || style.overflow_wrap == OverflowWrap::Anywhere
            {
                Overlong::BrokenInMinimum
            } else if style.overflow_wrap == OverflowWrap::BreakWord {
                Overlong::Broken
            } else {
                Overlong::Never
            },
        }
    }

    /// Whether `text` can break inside at all.
    fn apply_to(self, text: &str) -> bool {
        self.overlong != Overlong::Never || self.ordinary_in(text)
    }

    fn ordinary_in(self, text: &str) -> bool {
        match self.ordinary {
            Ordinary::Never => false,
            Ordinary::Wide | Ordinary::WidePunctuation => wide_text::may_be_wide(text),
            Ordinary::All => true,
        }
    }

    /// Whether a line may ordinarily break between the characters around `left` and `right`.
    fn between(self, left: &str, right: &str) -> bool {
        match self.ordinary {
            Ordinary::Never => false,
            Ordinary::Wide => wide_text::breaks_between(left, right, false),
            Ordinary::WidePunctuation => wide_text::breaks_between(left, right, true),
            Ordinary::All => true,
        }
    }
}

/// Whether a line may break between two texts that touch, which their scripts decide.
pub(super) fn breaks_between_texts(left: &InlineAtom, right: &InlineAtom) -> bool {
    let (
        InlineAtom::Text {
            text: left,
            breaks: before,
            ..
        },
        InlineAtom::Text {
            text: right,
            breaks: after,
            ..
        },
    ) = (left, right)
    else {
        return false;
    };
    // `break-all` text has its own breaks at its edges, in `unbreakable_run_widths`.
    let wide =
        |breaks: &WordBreaks| matches!(breaks.ordinary, Ordinary::Wide | Ordinary::WidePunctuation);
    wide(before)
        && wide(after)
        && (wide_text::may_be_wide(left) || wide_text::may_be_wide(right))
        && before.between(left, right)
        && after.between(left, right)
}

/// A character cluster of a word.
struct Cluster {
    /// Its end in the word's original text.
    end: usize,
    width: f32,
    /// Room that what follows needs on the same line when the line ends no earlier.
    attached: f32,
    /// A line may ordinarily end here.
    breaks: bool,
}

/// A word that can be broken between its character clusters.
pub(super) struct BreakableWord<'a> {
    /// The word on a line of its own: it takes the rest of the word after each break.
    rest: MeasuredAtom<'a>,
    /// The remaining clusters, last first.
    clusters: Vec<Cluster>,
    /// Whether a part between two ordinary breaks may be broken when it does not fit.
    overlong: bool,
}

impl<'a> BreakableWord<'a> {
    /// The part of the word that fits in `available`, which is the whole rest at the end.
    /// `None` when nothing that may stand alone fits. A line that is `empty` always takes some.
    pub(super) fn take(&mut self, available: f32, empty: bool) -> Option<MeasuredAtom<'a>> {
        let (count, width) = self.fitting(available, empty)?;
        let end = self.clusters[self.clusters.len() - count].end;
        self.clusters.truncate(self.clusters.len() - count);
        let start = self.rest.text_start;
        let (taken, rest) = self.rest.text?.split_at_checked(end - start)?;
        self.rest.text = Some(rest);
        self.rest.text_start = end;
        Some(MeasuredAtom {
            text: Some(taken),
            text_start: start,
            width,
            ..self.rest
        })
    }

    /// How many clusters the line takes, and their width.
    fn fitting(&self, available: f32, empty: bool) -> Option<(usize, f32)> {
        // A part that did not leave for a new line before this has no break in front of it.
        let forced = empty || !self.overlong;
        let mut width = 0.0;
        let (mut anywhere, mut ordinary) = (None, None);
        for (index, cluster) in self.clusters.iter().rev().enumerate() {
            width += cluster.width;
            let part = (index + 1, width);
            if width + cluster.attached > available + 1.0 / 64.0 {
                if !forced || ordinary.is_some() {
                    break;
                }
                // Nothing fits, so the line takes the least it can.
                if self.overlong {
                    return anywhere.or(Some(part));
                }
                if cluster.breaks {
                    return Some(part);
                }
                continue;
            }
            anywhere = Some(part);
            if cluster.breaks {
                ordinary = Some(part);
            }
        }
        ordinary.or(anywhere.filter(|_| self.overlong))
    }

    pub(super) fn is_used_up(&self) -> bool {
        self.clusters.is_empty()
    }
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    /// The clusters of `measured`, if its line may break inside it. `attached` is the width of
    /// what follows it without a break.
    pub(super) fn breakable_word<'a>(
        &mut self,
        measured: &MeasuredAtom<'a>,
        attached: f32,
    ) -> Option<BreakableWord<'a>> {
        let (InlineAtom::Text { font, breaks, .. }, Some(text)) = (measured.atom, measured.text)
        else {
            return None;
        };
        if !breaks.apply_to(text) {
            return None;
        }
        let ordinary = breaks.ordinary_in(text);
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
            clusters.push(Cluster {
                end: measured.text_start + end,
                width: cluster.rect.width,
                attached: 0.0,
                breaks: ordinary && breaks.between(&text[..end], &text[end..]),
            });
        }
        let overlong = breaks.overlong != Overlong::Never;
        if !overlong && !clusters.iter().any(|cluster| cluster.breaks) {
            return None;
        }
        let last = clusters.last_mut()?;
        (last.attached, last.breaks) = (attached, true);
        clusters.reverse();
        Some(BreakableWord {
            rest: *measured,
            clusters,
            overlong,
        })
    }

    /// The width that a line needs for `atom` to begin on it, where that is less than all of
    /// it: the space before the word and its first part.
    pub(super) fn leading_width(&mut self, atom: &InlineAtom) -> Option<f32> {
        let InlineAtom::Text {
            text, font, breaks, ..
        } = atom
        else {
            return None;
        };
        if !breaks.ordinary_in(text) {
            return None;
        }
        let word = text.len() - text.trim_start_matches(' ').len();
        let end = parts(&text[word..], *breaks).next()?.len();
        (word + end < text.len()).then(|| self.measurer.measure(&text[..word + end], font).0)
    }

    /// The parts of `atom` that no line may break, when it can break inside words and the
    /// min-content width counts that.
    pub(in crate::engine::layout) fn minimum_parts(
        &mut self,
        atom: &InlineAtom,
    ) -> Option<MinimumParts> {
        let InlineAtom::Text {
            text, font, breaks, ..
        } = atom
        else {
            return None;
        };
        let word = text.trim_start_matches(' ');
        if breaks.ordinary == Ordinary::All || breaks.overlong == Overlong::BrokenInMinimum {
            let mut characters = word.chars().collect::<Vec<_>>();
            characters.sort_unstable();
            characters.dedup();
            let widest = characters
                .into_iter()
                .map(|ch| self.measurer.measure(ch.encode_utf8(&mut [0; 4]), font).0)
                .reduce(f32::max)?;
            return Some(MinimumParts {
                first: widest,
                widest,
                last: widest,
                starts_apart: true,
            });
        }
        if !breaks.ordinary_in(word) {
            return None;
        }
        let parts = parts(word, *breaks).collect::<Vec<_>>();
        let [first, .., last] = parts[..] else {
            return None;
        };
        let mut distinct = parts.clone();
        distinct.sort_unstable();
        distinct.dedup();
        let widest = distinct
            .into_iter()
            .map(|part| self.measurer.measure(part, font).0)
            .fold(0.0, f32::max);
        Some(MinimumParts {
            first: self.measurer.measure(first, font).0,
            widest,
            last: self.measurer.measure(last, font).0,
            starts_apart: false,
        })
    }
}

/// The parts of `word` between its ordinary breaks.
fn parts(word: &str, breaks: WordBreaks) -> impl Iterator<Item = &str> {
    let mut rest = word;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let end = rest
            .grapheme_indices(true)
            .skip(1)
            .map(|(start, _)| start)
            .find(|start| breaks.between(&rest[..*start], &rest[*start..]))
            .unwrap_or(rest.len());
        let (part, after) = rest.split_at(end);
        rest = after;
        Some(part)
    })
}

#[cfg(test)]
mod tests;
