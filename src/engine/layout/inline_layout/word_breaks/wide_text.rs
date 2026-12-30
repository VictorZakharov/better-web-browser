//! Where Chinese, Japanese and Korean text breaks without spaces.
//!
//! The rules for a wide character's two sides, from Unicode's line breaking classes: a line may
//! end after it or start with it, unless punctuation has to stay with its neighbour.
//! https://www.unicode.org/reports/tr14/
//! https://drafts.csswg.org/css-text-3/#line-breaking
use icu_properties::{
    CodePointMapData,
    props::{EastAsianWidth, LineBreak},
};

/// Whether `text` can hold a wide character. All of them are U+1100 or later, whose first
/// UTF-8 byte is at least this; a few narrow ones share it.
pub(super) fn may_be_wide(text: &str) -> bool {
    text.bytes().any(|byte| byte >= 0xe1)
}

/// Whether a line may break between `left` and `right`, either of which is wide. `keep_all`
/// keeps two letters together, so only punctuation leaves a break.
pub(super) fn breaks_between(left: &str, right: &str, keep_all: bool) -> bool {
    let line_break = CodePointMapData::<LineBreak>::new();
    let base = |ch: &char| line_break.get(*ch) != LineBreak::CombiningMark;
    let (Some(left), Some(right)) = (left.chars().rev().find(base), right.chars().next()) else {
        return false;
    };
    (is_wide(left) || is_wide(right))
        && !(keep_all && left.is_alphanumeric() && right.is_alphanumeric())
        && !stays_with_next(left, line_break.get(left))
        && !stays_with_previous(right, line_break.get(right))
}

fn is_wide(ch: char) -> bool {
    matches!(
        CodePointMapData::<EastAsianWidth>::new().get(ch),
        EastAsianWidth::Wide | EastAsianWidth::Fullwidth
    )
}

fn stays_with_next(ch: char, class: LineBreak) -> bool {
    matches!(
        class,
        LineBreak::OpenPunctuation
            | LineBreak::PrefixNumeric
            | LineBreak::BreakBefore
            | LineBreak::Glue
            | LineBreak::WordJoiner
            | LineBreak::ZWJ
            | LineBreak::Space
    ) || class == LineBreak::Quotation && !closes_quotation(ch)
}

fn stays_with_previous(ch: char, class: LineBreak) -> bool {
    matches!(
        class,
        LineBreak::ClosePunctuation
            | LineBreak::CloseParenthesis
            | LineBreak::Exclamation
            | LineBreak::InfixNumeric
            | LineBreak::BreakSymbols
            | LineBreak::Nonstarter
            | LineBreak::PostfixNumeric
            | LineBreak::BreakAfter
            | LineBreak::Hyphen
            | LineBreak::Inseparable
            | LineBreak::CombiningMark
            | LineBreak::Glue
            | LineBreak::WordJoiner
            | LineBreak::ZWJ
            | LineBreak::ZWSpace
            | LineBreak::Space
    ) || class == LineBreak::Quotation && !opens_quotation(ch)
}

/// Straight quotation marks open and close, so they stay with both neighbours.
fn opens_quotation(ch: char) -> bool {
    matches!(ch, '\u{2018}' | '\u{201c}' | '\u{ab}' | '\u{2039}')
}

fn closes_quotation(ch: char) -> bool {
    matches!(ch, '\u{2019}' | '\u{201d}' | '\u{bb}' | '\u{203a}')
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_segmentation::UnicodeSegmentation;

    fn broken(text: &str, keep_all: bool) -> String {
        let mut broken = String::new();
        for (start, cluster) in text.grapheme_indices(true) {
            if start > 0 && breaks_between(&text[..start], cluster, keep_all) {
                broken.push('|');
            }
            broken.push_str(cluster);
        }
        broken
    }

    /// Chrome 1 px wide lines give these breaks.
    #[test]
    fn wide_text_breaks_where_chrome_breaks_it() {
        for (normal, keep_all) in [
            ("漢|字|仮|名", "漢字仮名"),
            ("こ|れ|は。|は|い", "これは。|はい"),
            ("漢|「字」|漢", "漢|「字」|漢"),
            ("ち|ょ|っ|と", "ちょっと"),
            ("ラ|ー|メ|ン", "ラーメン"),
            ("漢|12|字", "漢12字"),
            ("100|円", "100円"),
            ("50%|漢", "50%|漢"),
            ("漢！？|字", "漢！？|字"),
            ("日|本、|東|京", "日本、|東京"),
            ("한|국|어", "한국어"),
            ("a|😀|😀|b", "a|😀|😀|b"),
            ("漢…|字", "漢…|字"),
            ("漢・|字", "漢・|字"),
            ("漢|“字”|漢", "漢|“字”|漢"),
            ("（漢）|（字）", "（漢）|（字）"),
            ("漢-|字", "漢-|字"),
            ("漢|—|字", "漢|—|字"),
            ("漢々|字", "漢々字"),
            ("Hello|世|界", "Hello世界"),
            ("￥漢|字", "￥漢字"),
            ("か\u{3099}|き", "か\u{3099}き"),
            ("narrow words", "narrow words"),
        ] {
            let text = normal.replace('|', "");
            assert_eq!(broken(&text, false), normal);
            assert_eq!(broken(&text, true), keep_all);
        }
    }
}
