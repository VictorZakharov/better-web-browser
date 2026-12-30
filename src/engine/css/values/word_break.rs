//! Where a line may break inside a word.
//! https://drafts.csswg.org/css-text-3/#word-break-property
//! https://drafts.csswg.org/css-text-3/#overflow-wrap-property

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordBreak {
    Normal,
    BreakAll,
    /// Parsed and reported, but Chinese, Japanese and Korean text breaks only at spaces anyway.
    KeepAll,
    /// The legacy value that acts as `overflow-wrap: anywhere`.
    BreakWord,
}

impl WordBreak {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        [Self::Normal, Self::BreakAll, Self::KeepAll, Self::BreakWord]
            .into_iter()
            .find(|keyword| value.eq_ignore_ascii_case(keyword.css_keyword()))
    }

    pub(crate) fn css_keyword(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::BreakAll => "break-all",
            Self::KeepAll => "keep-all",
            Self::BreakWord => "break-word",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverflowWrap {
    Normal,
    BreakWord,
    Anywhere,
}

impl OverflowWrap {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        [Self::Normal, Self::BreakWord, Self::Anywhere]
            .into_iter()
            .find(|keyword| value.eq_ignore_ascii_case(keyword.css_keyword()))
    }

    pub(crate) fn css_keyword(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::BreakWord => "break-word",
            Self::Anywhere => "anywhere",
        }
    }
}
