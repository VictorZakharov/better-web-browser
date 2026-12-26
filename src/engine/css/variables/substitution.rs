//! Bounded component substitution and token-preserving reconstruction.
use super::*;
use cssparser::TokenSerializationType;
mod budget;
use budget::Budget;
#[cfg(test)]
mod tests;
pub(super) fn substitute_variable_references(
    value: &str,
    custom_properties: &HashMap<String, String>,
    stack: &mut Vec<String>,
    depth: usize,
) -> Option<String> {
    references(
        value,
        custom_properties,
        stack,
        depth,
        &mut Budget::default(),
    )
}

/// The substituted value, and every custom property that was looked up for it.
pub(super) fn substitute_and_report(
    value: &str,
    custom_properties: &HashMap<String, String>,
) -> (Option<String>, Vec<String>) {
    let mut budget = Budget::default();
    let result = references(value, custom_properties, &mut Vec::new(), 0, &mut budget);
    (result, budget.read)
}

fn references(
    value: &str,
    custom_properties: &HashMap<String, String>,
    stack: &mut Vec<String>,
    depth: usize,
    budget: &mut Budget,
) -> Option<String> {
    budget.source(value, depth)?;
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    components(&mut parser, Some(custom_properties), stack, depth, budget)
}

pub(super) fn substitute_component_values<'i, 't>(
    parser: &mut Parser<'i, 't>,
    custom_properties: Option<&HashMap<String, String>>,
    stack: &mut Vec<String>,
    depth: usize,
) -> Option<String> {
    components(
        parser,
        custom_properties,
        stack,
        depth,
        &mut Budget::default(),
    )
}

fn components<'i>(
    parser: &mut Parser<'i, '_>,
    custom_properties: Option<&HashMap<String, String>>,
    stack: &mut Vec<String>,
    depth: usize,
    budget: &mut Budget,
) -> Option<String> {
    if depth > 32 {
        budget.exhausted = true;
        return None;
    }
    let mut output = String::new();
    let mut previous = TokenSerializationType::Nothing;
    while !parser.is_exhausted() {
        budget.step()?;
        let start = parser.position();
        let token = parser.next_including_whitespace_and_comments();
        let token = token.ok()?.clone();
        if matches!(token, Token::Comment(_)) {
            continue;
        }
        if let Some(reference) = Reference::of(&token) {
            let replacement =
                reference.replacement(parser, custom_properties?, stack, depth, budget)?;
            push_replacement(&mut output, &replacement, &mut previous, budget)?;
            continue;
        }
        let current = token.serialization_type();
        push_separator(&mut output, previous, current, budget)?;
        previous = current;
        if opens_block(&token) {
            budget.token(&mut output, &token)?;
            let nested = parser.parse_nested_block(|nested| {
                components(nested, custom_properties, stack, depth + 1, budget)
                    .ok_or_else(|| nested.new_custom_error::<(), ()>(()))
            });
            budget.push(&mut output, &nested.ok()?)?;
            budget.push(&mut output, closing_text(&token))?;
            previous = TokenSerializationType::Other;
        } else if token_is_numeric(&token) {
            // cssparser's numeric token payload is f32. Preserve source
            // precision for the typed f64 evaluator and integer consumers.
            budget.push(&mut output, parser.slice_from(start))?;
        } else {
            budget.token(&mut output, &token)?;
        }
    }
    Some(output)
}

pub(super) fn opens_block(token: &Token<'_>) -> bool {
    matches!(
        token,
        Token::Function(_)
            | Token::ParenthesisBlock
            | Token::SquareBracketBlock
            | Token::CurlyBracketBlock
    )
}

fn closing_text(token: &Token<'_>) -> &'static str {
    match token {
        Token::SquareBracketBlock => "]",
        Token::CurlyBracketBlock => "}",
        _ => ")",
    }
}

fn token_is_numeric(token: &Token<'_>) -> bool {
    matches!(
        token,
        Token::Number { .. } | Token::Dimension { .. } | Token::Percentage { .. }
    )
}

/// Removing comments must not turn separate tokens into a dimension,
/// percentage, function, identifier, or operator. A comment separator
/// preserves adjacency without inventing author whitespace.
/// https://drafts.csswg.org/css-syntax-3/#serialization
fn push_separator(
    output: &mut String,
    previous: TokenSerializationType,
    next: TokenSerializationType,
    budget: &mut Budget,
) -> Option<()> {
    if previous.needs_separator_when_before(next) {
        budget.push(output, "/**/")?;
    }
    Some(())
}

fn push_replacement(
    output: &mut String,
    replacement: &str,
    previous: &mut TokenSerializationType,
    budget: &mut Budget,
) -> Option<()> {
    if let Some((first, last)) = serialization_edges(replacement)? {
        push_separator(output, *previous, first, budget)?;
        *previous = last;
    }
    budget.push(output, replacement)
}

type Nested<'i, T> = Result<T, cssparser::ParseError<'i, ()>>;

/// A function that is replaced by a value from outside the declaration.
#[derive(Clone, Copy)]
pub(super) enum Reference {
    Environment,
    Variable,
}

impl Reference {
    pub(super) fn of(token: &Token<'_>) -> Option<Self> {
        let Token::Function(name) = token else {
            return None;
        };
        if environment::is_environment_function(name) {
            Some(Self::Environment)
        } else {
            name.eq_ignore_ascii_case("var").then_some(Self::Variable)
        }
    }

    /// Reads the reference's name, and says whether a fallback follows it.
    pub(super) fn skip_to_fallback<'i>(self, input: &mut Parser<'i, '_>) -> Nested<'i, bool> {
        match self {
            Self::Environment => drop(environment::parse_reference(input)?),
            Self::Variable => drop(variable_name(input)?),
        }
        take_comma(input)
    }

    fn replacement(
        self,
        parser: &mut Parser<'_, '_>,
        custom_properties: &HashMap<String, String>,
        stack: &mut Vec<String>,
        depth: usize,
        budget: &mut Budget,
    ) -> Option<String> {
        let replacement = parser.parse_nested_block(|nested| {
            let (value, has_fallback) = match self {
                Self::Environment => {
                    let value = environment::parse_reference(nested)?;
                    (value.map(str::to_owned), take_comma(nested)?)
                }
                Self::Variable => {
                    let name = variable_name(nested)?;
                    let has_fallback = take_comma(nested)?;
                    let value = variable_value(name, custom_properties, stack, depth, budget);
                    // Exhaustion invalidates this declaration, even if a
                    // fallback exists. It is not a missing variable.
                    if budget.exhausted {
                        return Err(nested.new_custom_error(()));
                    }
                    (value, has_fallback)
                }
            };
            if let Some(value) = value {
                consume_component_values(nested)?;
                return Ok(value);
            }
            let fallback = has_fallback
                .then(|| components(nested, Some(custom_properties), stack, depth + 1, budget));
            fallback
                .flatten()
                .ok_or_else(|| nested.new_custom_error(()))
        });
        replacement.ok()
    }
}

fn variable_name<'i>(input: &mut Parser<'i, '_>) -> Nested<'i, String> {
    let name = input.expect_ident_cloned()?.to_string();
    if !name.starts_with("--") {
        return Err(input.new_custom_error(()));
    }
    input.skip_whitespace();
    Ok(name)
}

/// Whether a fallback follows. Anything but a comma after the name is invalid.
fn take_comma<'i>(input: &mut Parser<'i, '_>) -> Nested<'i, bool> {
    if input.is_exhausted() {
        return Ok(false);
    }
    input.expect_comma()?;
    Ok(true)
}

fn variable_value(
    name: String,
    custom_properties: &HashMap<String, String>,
    stack: &mut Vec<String>,
    depth: usize,
    budget: &mut Budget,
) -> Option<String> {
    if !budget.read.contains(&name) {
        budget.read.push(name.clone());
    }
    if stack.contains(&name) {
        return None;
    }
    let value = custom_properties.get(&name)?;
    stack.push(name);
    let replacement = references(value, custom_properties, stack, depth + 1, budget);
    stack.pop();
    replacement
}

fn consume_component_values<'i, 't>(
    parser: &mut Parser<'i, 't>,
) -> Result<(), cssparser::ParseError<'i, ()>> {
    consume_bounded_components(parser, 0)
}

fn consume_bounded_components<'i>(
    parser: &mut Parser<'i, '_>,
    depth: usize,
) -> Result<(), cssparser::ParseError<'i, ()>> {
    if depth > 32 {
        return Err(parser.new_custom_error(()));
    }
    while !parser.is_exhausted() {
        let token = parser.next_including_whitespace_and_comments()?.clone();
        if matches!(
            token,
            Token::Function(_)
                | Token::ParenthesisBlock
                | Token::SquareBracketBlock
                | Token::CurlyBracketBlock
        ) {
            parser.parse_nested_block(|nested| consume_bounded_components(nested, depth + 1))?;
        }
    }
    Ok(())
}

fn serialization_edges(
    value: &str,
) -> Option<Option<(TokenSerializationType, TokenSerializationType)>> {
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    let mut first = None;
    let mut last = TokenSerializationType::Nothing;
    while let Ok(token) = parser.next_including_whitespace_and_comments().cloned() {
        if matches!(token, Token::Comment(_)) {
            continue;
        }
        let current = token.serialization_type();
        first.get_or_insert(current);
        last = current;
        if matches!(
            token,
            Token::Function(_)
                | Token::ParenthesisBlock
                | Token::SquareBracketBlock
                | Token::CurlyBracketBlock
        ) {
            parser.parse_nested_block(consume_component_values).ok()?;
            last = TokenSerializationType::Other;
        }
    }
    Some(first.map(|first| (first, last)))
}
