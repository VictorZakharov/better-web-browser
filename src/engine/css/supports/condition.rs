//! Token-level grammar for CSS Conditional Rules feature queries.
//!
//! Parsing and evaluation are deliberately separate outcomes: an invalid condition is not
//! `false` that can be inverted by `not`. General-enclosed syntax is valid but evaluates false.
//! https://drafts.csswg.org/css-conditional-3/#at-supports

use crate::engine::css::syntax::closing_bracket;
use cssparser::{ParseError, Parser, ParserInput, ToCss, Token};
use std::{iter::Peekable, str::Chars};

type Result<'i, T> = std::result::Result<T, ParseError<'i, ()>>;
const MAX_DEPTH: usize = 32;

pub(super) fn evaluate(source: &str) -> bool {
    parse(source).unwrap_or(false)
}

pub(super) fn valid(source: &str) -> bool {
    parse(source).is_some()
}

/// An import `supports()` modifier also accepts a bare CSS declaration, with the enclosing
/// feature-query parentheses implied. This checks grammar, not whether the property is known.
pub(super) fn declaration_valid(source: &str) -> bool {
    if !balanced(source) {
        return false;
    }
    let mut input = ParserInput::new(source);
    let mut parser = Parser::new(&mut input);
    parser
        .parse_entirely(|parser| {
            parser.expect_ident_cloned()?;
            parser.expect_colon()?;
            let value = component_text(parser, 0, false)?;
            declaration_value(&value)
                .map(|_| ())
                .ok_or_else(|| parser.new_custom_error(()))
        })
        .is_ok()
}

fn parse(source: &str) -> Option<bool> {
    if !balanced(source) {
        return None;
    }
    let mut input = ParserInput::new(source);
    let mut parser = Parser::new(&mut input);
    parser.parse_entirely(|parser| condition(parser, 0)).ok()
}

fn condition<'i>(input: &mut Parser<'i, '_>, depth: usize) -> Result<'i, bool> {
    if depth >= MAX_DEPTH {
        return Err(input.new_custom_error(()));
    }
    let start = input.state();
    let (first, _) = next_significant(input)?;
    if matches!(first, Token::Ident(ref ident) if ident.eq_ignore_ascii_case("not")) {
        return Ok(!separated_operand(input, depth + 1)?);
    }
    input.reset(&start);

    let (mut result, _) = in_parens(input, depth + 1)?;
    let mut operator = None;
    while !input.is_exhausted() {
        let current = boolean_operator(input)?;
        if operator.is_some_and(|previous| previous != current) {
            return Err(input.new_custom_error(()));
        }
        operator = Some(current);
        let next = separated_operand(input, depth + 1)?;
        result = current.apply(result, next);
    }
    Ok(result)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Boolean {
    And,
    Or,
}

impl Boolean {
    fn apply(self, left: bool, right: bool) -> bool {
        match self {
            Self::And => left && right,
            Self::Or => left || right,
        }
    }
}

fn boolean_operator<'i>(input: &mut Parser<'i, '_>) -> Result<'i, Boolean> {
    match next_significant(input)? {
        (Token::Ident(ident), true) if ident.eq_ignore_ascii_case("and") => Ok(Boolean::And),
        (Token::Ident(ident), true) if ident.eq_ignore_ascii_case("or") => Ok(Boolean::Or),
        _ => Err(input.new_custom_error(())),
    }
}

/// An operand after an operator, which whitespace or a comment must separate from it.
fn separated_operand<'i>(input: &mut Parser<'i, '_>, depth: usize) -> Result<'i, bool> {
    let (value, separated) = in_parens(input, depth)?;
    if separated {
        Ok(value)
    } else {
        Err(input.new_custom_error(()))
    }
}

fn in_parens<'i>(input: &mut Parser<'i, '_>, depth: usize) -> Result<'i, (bool, bool)> {
    if depth >= MAX_DEPTH {
        return Err(input.new_custom_error(()));
    }
    let (token, separated) = next_significant(input)?;
    let result = match token {
        Token::ParenthesisBlock => input.parse_nested_block(|nested| group(nested, depth + 1))?,
        Token::Function(name) => input.parse_nested_block(|nested| {
            let arguments = component_text(nested, depth + 1, true)?;
            Ok(name.eq_ignore_ascii_case("selector") && super::selector::supports(&arguments))
        })?,
        _ => return Err(input.new_custom_error(())),
    };
    Ok((result, separated))
}

fn group<'i>(input: &mut Parser<'i, '_>, depth: usize) -> Result<'i, bool> {
    if depth >= MAX_DEPTH {
        return Err(input.new_custom_error(()));
    }
    if let Ok(value) = input.try_parse(|parser| parser.parse_entirely(|p| condition(p, depth + 1)))
    {
        return Ok(value);
    }
    let start = input.state();
    if let Ok(result) = input.try_parse(|parser| {
        let property = parser.expect_ident_cloned()?;
        parser.expect_colon()?;
        let value = component_text(parser, depth + 1, false)?;
        // A declaration-form feature query accepts an importance annotation, unlike the
        // value argument of CSS.supports(property, value). The annotation does not alter
        // whether the property/value pair is supported.
        // https://drafts.csswg.org/css-conditional-3/#at-supports
        Ok::<_, ParseError<'i, ()>>(
            declaration_value(&value)
                .is_some_and(|value| super::supports_declaration(&property, value.trim())),
        )
    }) {
        return Ok(result);
    }
    input.reset(&start);
    // A parenthesized but unknown expression is the forward-compatible general-enclosed form.
    // It is false, rather than a parse error, so `not (future-feature)` can be true.
    component_text(input, depth + 1, true)?;
    Ok(false)
}

fn next_significant<'i>(input: &mut Parser<'i, '_>) -> Result<'i, (Token<'i>, bool)> {
    let mut separated = false;
    loop {
        let token = input.next_including_whitespace_and_comments()?.clone();
        match token {
            Token::WhiteSpace(_) | Token::Comment(_) => separated = true,
            _ if token.is_parse_error() => return Err(input.new_custom_error(())),
            _ => return Ok((token, separated)),
        }
    }
}

/// Serialize actual tokens, replacing removed comments with a separator so that values cannot
/// accidentally gain support by concatenating identifiers across a comment boundary.
fn component_text<'i>(
    input: &mut Parser<'i, '_>,
    depth: usize,
    nested: bool,
) -> Result<'i, String> {
    if depth >= MAX_DEPTH {
        return Err(input.new_custom_error(()));
    }
    let mut output = String::new();
    while !input.is_exhausted() {
        let token = input.next_including_whitespace_and_comments()?.clone();
        if token.is_parse_error() || (!nested && matches!(token, Token::Semicolon)) {
            return Err(input.new_custom_error(()));
        }
        if matches!(token, Token::Comment(_)) {
            output.push(' ');
            continue;
        }
        output.push_str(&token.to_css_string());
        if let Some(close) = closing_bracket(&token) {
            output.push_str(
                &input.parse_nested_block(|inner| component_text(inner, depth + 1, true))?,
            );
            output.push(close);
        }
    }
    Ok(output)
}

/// Remove a terminal top-level `!important` using CSS tokens. Other top-level `!` tokens
/// cannot be part of a declaration value (CSS Syntax's `<declaration-value>` production).
fn declaration_value(value: &str) -> Option<&str> {
    parsed_declaration_value(value, true)
}

/// The two-argument CSS.supports(property, value) overload parses a property value, not a
/// declaration. In particular it must reject a priority annotation instead of stripping it.
pub(in crate::engine::css) fn property_value(value: &str) -> Option<String> {
    parsed_declaration_value(value, false)?;
    // CSS.supports(property, value) parses the value as CSS tokens. Passing the original
    // source through to string-based property parsers would leave comments and escapes in
    // place, even though the CSS tokenizer has already consumed/decoded them. Serializing
    // the token stream also keeps a separator at each removed comment boundary, so
    // `gr/**/id` cannot accidentally become the supported value `grid`.
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    parser
        .parse_entirely(|parser| component_text(parser, 0, false))
        .ok()
}

fn parsed_declaration_value(value: &str, allow_important: bool) -> Option<&str> {
    if !balanced(value) {
        return None;
    }
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    let mut priority = Priority::default();
    while !parser.is_exhausted() {
        let start = parser.position().byte_index();
        let token = parser
            .next_including_whitespace_and_comments()
            .ok()?
            .clone();
        if token.is_parse_error() || matches!(token, Token::Semicolon) {
            return None;
        }
        priority.see(&token, start);
        if closing_bracket(&token).is_some() {
            parser
                .parse_nested_block(|nested| component_text(nested, 1, true).map(|_| ()))
                .ok()?;
        }
    }
    if priority.stray_bang {
        return None;
    }
    match (priority.bang, priority.complete) {
        (None, _) => Some(value),
        (Some(bang), true) if allow_important => Some(value.get(..bang)?.trim_end()),
        _ => None,
    }
}

/// The `!important` that the tokens so far end with.
#[derive(Default)]
struct Priority {
    bang: Option<usize>,
    complete: bool,
    /// A `!` that is not part of a terminal `!important`.
    stray_bang: bool,
}

impl Priority {
    fn see(&mut self, token: &Token<'_>, start: usize) {
        match token {
            Token::WhiteSpace(_) | Token::Comment(_) => {}
            Token::Delim('!') => {
                self.stray_bang |= self.bang.is_some();
                self.bang = Some(start);
                self.complete = false;
            }
            Token::Ident(ident)
                if ident.eq_ignore_ascii_case("important") && self.bang.is_some() =>
            {
                self.stray_bang |= self.complete;
                self.complete = true;
            }
            _ => {
                self.stray_bang |= self.bang.is_some();
                self.bang = None;
                self.complete = false;
            }
        }
    }
}

/// CSS Syntax closes open blocks at EOF for error recovery. A feature query must not convert
/// such a malformed prelude into `not false == true`.
fn balanced(source: &str) -> bool {
    let mut blocks = Vec::new();
    let mut chars = source.chars().peekable();
    while let Some(ch) = chars.next() {
        match skip_opaque(ch, &mut chars) {
            None => return false,
            Some(true) => continue,
            Some(false) => {}
        }
        match ch {
            '(' | '[' | '{' => blocks.push(ch),
            ')' | ']' | '}' if blocks.pop() != Some(opening_bracket(ch)) => return false,
            _ => {}
        }
        if blocks.len() >= MAX_DEPTH {
            return false;
        }
    }
    blocks.is_empty()
}

fn opening_bracket(close: char) -> char {
    match close {
        ')' => '(',
        ']' => '[',
        _ => '{',
    }
}

/// Skips the rest of an escape, string or comment that starts with `first`, and returns
/// whether there was one. `None` when it has no end.
fn skip_opaque(first: char, chars: &mut Peekable<Chars<'_>>) -> Option<bool> {
    match first {
        '\\' => {
            chars.next()?;
        }
        '\'' | '"' => skip_string(first, chars)?,
        '/' if chars.peek() == Some(&'*') => {
            chars.next();
            while chars.next()? != '*' || chars.peek() != Some(&'/') {}
            chars.next();
        }
        _ => return Some(false),
    }
    Some(true)
}

fn skip_string(quote: char, chars: &mut Peekable<Chars<'_>>) -> Option<()> {
    loop {
        let character = chars.next()?;
        if character == '\\' {
            chars.next()?;
        } else if character == quote {
            return Some(());
        }
    }
}
