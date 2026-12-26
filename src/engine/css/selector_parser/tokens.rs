//! Complex-selector combinators outside strings and balanced functional arguments.

use super::*;

pub(super) fn selector_tokens(input: &str) -> Vec<SelectorToken> {
    let mut tokenizer = Tokenizer {
        input,
        tokens: Vec::new(),
        start: 0,
        pending_space: false,
    };
    let mut nesting = Nesting::default();
    let mut cursor = 0;
    while let Some(character) = ident::next_char(input, cursor) {
        if character == '\\' {
            tokenizer.end_space();
            let Some((_, end)) = ident::consume_escape(input, cursor) else {
                return Vec::new();
            };
            cursor = end;
            continue;
        }
        let end = cursor + character.len_utf8();
        if !nesting.track(character) {
            let combinator = combinator(character);
            if nesting.is_open() {
                tokenizer.end_space();
            } else if let Some(combinator) = combinator {
                tokenizer.end_compound(cursor, end);
                tokenizer.tokens.push(SelectorToken::Combinator(combinator));
                tokenizer.pending_space = false;
            } else if character.is_whitespace() {
                tokenizer.end_compound(cursor, end);
                tokenizer.pending_space = true;
            } else {
                tokenizer.end_space();
            }
        }
        cursor = end;
    }
    if nesting.is_open() {
        return Vec::new();
    }
    tokenizer.end_compound(input.len(), input.len());
    tokenizer.tokens
}

fn combinator(character: char) -> Option<Combinator> {
    match character {
        '>' => Some(Combinator::Child),
        '+' => Some(Combinator::AdjacentSibling),
        '~' => Some(Combinator::GeneralSibling),
        _ => None,
    }
}

struct Tokenizer<'a> {
    input: &'a str,
    tokens: Vec<SelectorToken>,
    /// Where the current compound starts.
    start: usize,
    /// White space was read, which is a combinator if another compound follows.
    pending_space: bool,
}

impl Tokenizer<'_> {
    fn end_compound(&mut self, end: usize, next: usize) {
        append_compound(&mut self.tokens, &self.input[self.start..end]);
        self.start = next;
    }

    fn end_space(&mut self) {
        if std::mem::take(&mut self.pending_space)
            && !matches!(self.tokens.last(), Some(SelectorToken::Combinator(_)))
        {
            self.tokens
                .push(SelectorToken::Combinator(Combinator::Descendant));
        }
    }
}

/// The brackets and quotes around the current character.
#[derive(Default)]
struct Nesting {
    parentheses: u32,
    brackets: u32,
    quote: Option<char>,
}

impl Nesting {
    /// Whether `character` is a delimiter or inside a string, and so separates nothing.
    fn track(&mut self, character: char) -> bool {
        if let Some(active) = self.quote {
            if character == active {
                self.quote = None;
            }
            return true;
        }
        match character {
            '\'' | '"' => self.quote = Some(character),
            '(' => self.parentheses += 1,
            ')' => self.parentheses = self.parentheses.saturating_sub(1),
            '[' => self.brackets += 1,
            ']' => self.brackets = self.brackets.saturating_sub(1),
            _ => return false,
        }
        true
    }

    fn is_open(&self) -> bool {
        self.quote.is_some() || self.parentheses != 0 || self.brackets != 0
    }
}

pub(super) fn find_attribute_end(input: &str, open: usize) -> Option<usize> {
    let mut cursor = open + 1;
    let mut quote = None;
    while let Some(character) = ident::next_char(input, cursor) {
        if character == '\\' {
            cursor = ident::consume_escape(input, cursor)?.1;
            continue;
        }
        match (quote, character) {
            (Some(active), candidate) if candidate == active => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, ']') => return Some(cursor),
            _ => {}
        }
        cursor += character.len_utf8();
    }
    None
}

fn append_compound(tokens: &mut Vec<SelectorToken>, input: &str) {
    let text = super::trim_selector(input);
    if !text.is_empty() {
        tokens.push(SelectorToken::Compound(text.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_and_escaped_combinators_remain_inside_compounds() {
        let tokens = selector_tokens(r#"[data-label="a > b"] + .x\+y"#);
        assert_eq!(tokens.len(), 3);
        assert!(
            matches!(&tokens[0], SelectorToken::Compound(value) if value == "[data-label=\"a > b\"]")
        );
        assert!(matches!(
            &tokens[1],
            SelectorToken::Combinator(Combinator::AdjacentSibling)
        ));
        assert!(matches!(&tokens[2], SelectorToken::Compound(value) if value == r".x\+y"));
    }

    #[test]
    fn hexadecimal_escape_consumes_terminating_whitespace() {
        let tokens = selector_tokens(r".\31 23 > span");
        assert_eq!(tokens.len(), 3);
        assert!(matches!(&tokens[0], SelectorToken::Compound(value) if value == r".\31 23"));
    }
}
