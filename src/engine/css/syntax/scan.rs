//! Character scans that keep out of strings and escapes.
use cssparser::Token;

/// The characters outside strings and escapes, with their offsets.
pub(in crate::engine::css) struct Unquoted<'a> {
    characters: std::str::CharIndices<'a>,
    quote: Option<char>,
}

impl<'a> Unquoted<'a> {
    pub(in crate::engine::css) fn new(input: &'a str) -> Self {
        Self {
            characters: input.char_indices(),
            quote: None,
        }
    }
}

impl Iterator for Unquoted<'_> {
    type Item = (usize, char);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let (offset, character) = self.characters.next()?;
            match (self.quote, character) {
                (_, '\\') => {
                    self.characters.next();
                }
                (Some(active), _) if character == active => self.quote = None,
                (Some(_), _) => {}
                (None, '\'' | '"') => self.quote = Some(character),
                (None, _) => return Some((offset, character)),
            }
        }
    }
}

/// Open brackets of each kind. A closing bracket without an opening one is ignored.
#[derive(Default)]
pub(super) struct Nesting {
    parentheses: u32,
    brackets: u32,
    braces: u32,
}

impl Nesting {
    /// Counts a bracket, or returns false for any other character.
    #[inline]
    pub(super) fn count(&mut self, character: char) -> bool {
        match character {
            '(' => self.parentheses += 1,
            ')' => self.parentheses = self.parentheses.saturating_sub(1),
            '[' => self.brackets += 1,
            ']' => self.brackets = self.brackets.saturating_sub(1),
            '{' => self.braces += 1,
            '}' => self.braces = self.braces.saturating_sub(1),
            _ => return false,
        }
        true
    }

    #[inline]
    pub(super) fn is_top_level(&self) -> bool {
        self.parentheses == 0 && self.brackets == 0 && self.braces == 0
    }
}

/// The character that ends the block which a token opens.
pub(in crate::engine::css) fn closing_bracket(token: &Token<'_>) -> Option<char> {
    match token {
        Token::Function(_) | Token::ParenthesisBlock => Some(')'),
        Token::SquareBracketBlock => Some(']'),
        Token::CurlyBracketBlock => Some('}'),
        _ => None,
    }
}
