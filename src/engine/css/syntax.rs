//! Shared delimiter and balanced-block CSS syntax helpers.
mod components;
mod function;
mod scan;
pub(super) use components::{borrowed_components, components};
pub(super) use function::{function, ident};
use scan::Nesting;
pub(super) use scan::{Unquoted, closing_bracket};

/// Match an at-keyword without confusing `@media` with `@media-custom`.
pub(super) fn at_rule_prelude<'a>(input: &'a str, name: &str) -> Option<&'a str> {
    let prefix_len = name.len() + 1;
    let prefix = input.get(..prefix_len)?;
    if !prefix.starts_with('@') || !prefix[1..].eq_ignore_ascii_case(name) {
        return None;
    }
    let rest = &input[prefix_len..];
    (rest.is_empty() || !rest.starts_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '-')).then(
        || {
            let mut rest = rest.trim();
            while let Some(comment) = rest.strip_prefix("/**/") {
                rest = comment.trim_start();
            }
            rest
        },
    )
}

/// Whether `source` may hold an at-rule that [`at_rule_prelude`] recognizes under one of
/// `names`. Removing comments never joins tokens, and at-rule names are compared without
/// decoding escapes, so a source that lacks every literal keyword has none of these rules.
pub(super) fn may_contain_at_rule(source: &str, names: &[&str]) -> bool {
    let bytes = source.as_bytes();
    bytes
        .iter()
        .enumerate()
        .filter(|(_, byte)| **byte == b'@')
        .any(|(at, _)| {
            names.iter().any(|name| {
                bytes
                    .get(at + 1..at + 1 + name.len())
                    .is_some_and(|word| word.eq_ignore_ascii_case(name.as_bytes()))
            })
        })
}

pub(super) fn skip_css_whitespace(input: &str, mut cursor: usize) -> usize {
    while cursor < input.len() && input.as_bytes()[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    cursor
}

pub(super) fn find_css_delimiter(input: &str, start: usize, wanted: char) -> Option<usize> {
    let mut parentheses = 0_u32;
    for (offset, character) in Unquoted::new(&input[start..]) {
        match character {
            '(' => parentheses += 1,
            ')' => parentheses = parentheses.saturating_sub(1),
            candidate if candidate == wanted && parentheses == 0 => return Some(start + offset),
            _ => {}
        }
    }
    None
}

pub(super) fn find_matching_brace(input: &str, open: usize) -> Option<usize> {
    find_matching(input, open, '{', '}')
}

pub(super) fn find_matching_parenthesis(input: &str, open: usize) -> Option<usize> {
    find_matching(input, open, '(', ')')
}

fn find_matching(input: &str, start: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0_i32;
    for (offset, character) in Unquoted::new(&input[start..]) {
        if character == open {
            depth += 1;
        } else if character == close {
            depth -= 1;
            if depth == 0 {
                return Some(start + offset);
            }
        }
    }
    None
}

pub(super) fn split_css_top_level(input: &str, delimiter: char) -> impl Iterator<Item = &str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut nesting = Nesting::default();
    for (index, character) in Unquoted::new(input) {
        if !nesting.count(character) && character == delimiter && nesting.is_top_level() {
            parts.push(&input[start..index]);
            start = index + character.len_utf8();
        }
    }
    parts.push(&input[start..]);
    parts.into_iter()
}

pub(super) fn split_css_once(input: &str, delimiter: char) -> Option<(&str, &str)> {
    let mut parentheses = 0_i32;
    let mut quote = None;
    for (index, character) in input.char_indices() {
        match (quote, character) {
            (Some(active), candidate) if candidate == active => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, '(') => parentheses += 1,
            (None, ')') => parentheses = (parentheses - 1).max(0),
            (None, candidate) if candidate == delimiter && parentheses == 0 => {
                return Some((&input[..index], &input[index + character.len_utf8()..]));
            }
            _ => {}
        }
    }
    None
}

/// Fills the slot of a component that may occur once, or returns `None` for a second one.
pub(super) fn fill_once<T>(slot: &mut Option<T>, value: T) -> Option<()> {
    slot.replace(value).is_none().then_some(())
}
