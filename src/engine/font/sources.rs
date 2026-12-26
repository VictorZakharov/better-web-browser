//! CSS Fonts 4 source-list parsing uses cssparser's tokenizer and component
//! recovery. A filename extension never overrides an unsupported format hint.
//! https://drafts.csswg.org/css-fonts-4/#src-desc
use cssparser::{ParseError, Parser, ParserInput, Token};

const MAX_SOURCE_BYTES: usize = 16 * 1024;
const MAX_SOURCES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FontSource {
    Url(String),
    Local(String),
}

/// Keep syntactically valid local names, even though loading local aliases is
/// not implemented yet. They remain valid FontFace sources, not SyntaxErrors.
pub(crate) fn parse(value: &str) -> Option<Vec<FontSource>> {
    parse_with_limit(value, MAX_SOURCE_BYTES)
}

pub(super) fn parse_with_limit(value: &str, max_bytes: usize) -> Option<Vec<FontSource>> {
    if value.len() > max_bytes {
        return None;
    }
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    let mut count = 0;
    let sources = parser.parse_comma_separated_ignoring_errors(|item| {
        count += 1;
        if count > MAX_SOURCES {
            return Err(item.new_custom_error(()));
        }
        source(item)
    });
    (count <= MAX_SOURCES && !sources.is_empty()).then_some(sources)
}

fn source<'i>(parser: &mut Parser<'i, '_>) -> Result<FontSource, ParseError<'i, ()>> {
    if let Some(name) = function(parser, "local", local_name)? {
        parser.expect_exhausted()?;
        return Ok(FontSource::Local(name));
    }
    // expect_url(), unlike expect_url_or_string(), does not accept a naked CSS
    // string in the place of the required <url> production.
    let url = parser.expect_url()?.to_string();
    if function(parser, "format", is_supported_format)? == Some(false)
        || function(parser, "tech", is_supported_technology)? == Some(false)
    {
        return Err(parser.new_custom_error(()));
    }
    parser.expect_exhausted()?;
    Ok(FontSource::Url(url))
}

/// The value of the function `name` when it comes next.
fn function<'i, T>(
    parser: &mut Parser<'i, '_>,
    name: &str,
    arguments: impl for<'t> FnOnce(&mut Parser<'i, 't>) -> Result<T, ParseError<'i, ()>>,
) -> Result<Option<T>, ParseError<'i, ()>> {
    if parser
        .try_parse(|p| p.expect_function_matching(name))
        .is_err()
    {
        return Ok(None);
    }
    parser.parse_nested_block(arguments).map(Some)
}

fn local_name<'i>(p: &mut Parser<'i, '_>) -> Result<String, ParseError<'i, ()>> {
    let start = p.position();
    while !p.is_exhausted() {
        p.next()?;
    }
    let mut families = crate::engine::css::font_family::parse(p.slice_from(start))
        .ok_or_else(|| p.new_custom_error(()))?;
    if families.len() != 1 {
        return Err(p.new_custom_error(()));
    }
    match families.remove(0) {
        crate::engine::css::font_family::Family::Named(name) => Ok(name),
        _ => Err(p.new_custom_error(())),
    }
}

fn is_supported_format<'i>(p: &mut Parser<'i, '_>) -> Result<bool, ParseError<'i, ()>> {
    let format = match p.next()?.clone() {
        Token::Ident(value) | Token::QuotedString(value) => value,
        _ => return Err(p.new_custom_error(())),
    };
    p.expect_exhausted()?;
    // Variable-axis selection is not complete, so do not advertise the
    // legacy *-variations aliases as implemented font technology.
    Ok(matches!(
        format.to_ascii_lowercase().as_str(),
        "woff" | "woff2" | "truetype" | "opentype"
    ))
}

fn is_supported_technology<'i>(p: &mut Parser<'i, '_>) -> Result<bool, ParseError<'i, ()>> {
    let values = p.parse_comma_separated(|p| {
        let name = p.expect_ident_cloned()?;
        p.expect_exhausted()?;
        Ok::<_, ParseError<'i, ()>>(name.eq_ignore_ascii_case("features-opentype"))
    })?;
    Ok(!values.is_empty() && values.iter().all(|v| *v))
}

#[cfg(test)]
mod tests;
