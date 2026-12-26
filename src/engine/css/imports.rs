//! Tokenized, top-level import discovery shared by loading and cascade assembly.
//! https://www.w3.org/TR/css-cascade-5/#at-import
use super::layers::{LayerPath, parse_layer_name};
use super::media::{MediaEnvironment, media_matches_for_environment};
use super::syntax::closing_bracket;
use crate::limits::{MAX_CSS_SOURCE_BYTES, bounded_utf8_prefix};
use cssparser::{
    AtRuleParser, CowRcStr, ParseError, Parser, ParserInput, ParserState, QualifiedRuleParser,
    StyleSheetParser, ToCss, Token,
};
mod graph;
#[cfg(test)]
#[path = "imports/tests.rs"]
mod graph_tests;
#[cfg(test)]
#[path = "imports/scope_tests.rs"]
mod scope_tests;
pub(crate) use graph::expand_owned;
pub(crate) use graph::{Expansion, expand};
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SheetOverride {
    pub(crate) path: Vec<usize>,
    pub(crate) source: String,
    pub(crate) media: String,
    pub(crate) disabled: bool,
}
pub(crate) fn resolve(base: &str, href: &str) -> Option<String> {
    let url = crate::navigation::resolve_url(base, href)?;
    Some(url.split('#').next().unwrap_or(&url).to_string())
}
// Bound occurrence expansion as well as distinct downloads: repeated/diamond imports
// may legitimately repeat rules, but must not amplify bounded inputs exponentially.
const MAX_IMPORT_OCCURRENCES: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Import {
    pub(crate) href: String,
    pub(crate) media: String,
    pub(crate) supports: Option<String>,
    pub(crate) layer: Option<String>,
    /// None: no import scope; empty: implicit owner-parent scope from either `scope`
    /// or `scope()` (canonicalized to the bare form in CSSOM); otherwise function contents.
    pub(crate) scope: Option<String>,
    /// Layer statements preceding this occurrence in its own stylesheet. Cascade 6 allows
    /// these between imports, so they cannot all be hoisted to the beginning of the sheet.
    pub(crate) preceding_layers: Vec<LayerPath>,
}

impl Import {
    pub(crate) fn matches(&self, environment: MediaEnvironment) -> bool {
        self.supports.as_ref().is_none_or(|condition| {
            super::supports::supports_matches(condition)
                || super::supports::supports_matches(&format!("({condition})"))
        }) && media_matches_for_environment(&self.media, environment)
    }
}

pub(crate) fn parse(source: &str) -> Vec<Import> {
    if !source.contains('@') {
        return Vec::new();
    }
    let (source, _) = bounded_utf8_prefix(source, MAX_CSS_SOURCE_BYTES);
    let mut input = ParserInput::new(source);
    let mut input = Parser::new(&mut input);
    let closed = std::cell::Cell::new(false);
    let mut rules = ImportParser {
        closed: &closed,
        pending_layers: Vec::new(),
    };
    // Once any other rule closes the import prelude, every later rule is rejected, so the
    // rest of the sheet is not tokenized.
    StyleSheetParser::new(&mut input, &mut rules)
        .take_while(|_| !closed.get())
        .filter_map(Result::ok)
        .flatten()
        .take(MAX_IMPORT_OCCURRENCES + 1)
        .collect()
}

struct ImportParser<'a> {
    closed: &'a std::cell::Cell<bool>,
    pending_layers: Vec<LayerPath>,
}

impl<'i> AtRuleParser<'i> for ImportParser<'_> {
    type Prelude = Option<Import>;
    type AtRule = Option<Import>;
    type Error = ();

    fn parse_prelude<'t>(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::Prelude, ParseError<'i, ()>> {
        if self.closed.get() {
            return Err(input.new_custom_error(()));
        }
        if name.eq_ignore_ascii_case("layer") {
            let statement = condition_text(input, 0)?;
            if let Some(names) =
                super::layers::parse_layer_statement(&format!("@layer {statement}"))
            {
                self.pending_layers.extend(names);
            }
            return Ok(None);
        }
        if !name.eq_ignore_ascii_case("import") {
            self.closed.set(true);
            return Err(input.new_custom_error(()));
        }
        let href = input.expect_url_or_string()?.to_string();
        // The token stream that remains after the modifiers is the media-query list.
        let modifiers = Modifiers::parse(input)?;
        let media = condition_text(input, 0)?;
        Ok(Some(Import {
            href,
            media,
            supports: modifiers.supports,
            layer: modifiers.layer,
            scope: modifiers.scope,
            preceding_layers: std::mem::take(&mut self.pending_layers),
        }))
    }

    fn rule_without_block(
        &mut self,
        prelude: Self::Prelude,
        _: &ParserState,
    ) -> Result<Self::AtRule, ()> {
        Ok(prelude)
    }

    fn parse_block<'t>(
        &mut self,
        _: Self::Prelude,
        _: &ParserState,
        input: &mut Parser<'i, 't>,
    ) -> Result<Self::AtRule, ParseError<'i, ()>> {
        self.closed.set(true);
        Err(input.new_custom_error(()))
    }
}

/// Cascade 6 allows these three modifiers in any order, but no modifier can appear twice.
#[derive(Default)]
struct Modifiers {
    layer: Option<String>,
    scope: Option<String>,
    supports: Option<String>,
}

#[derive(Clone, Copy)]
enum Modifier {
    Layer,
    Scope,
    Supports,
}

impl Modifiers {
    fn parse<'i>(input: &mut Parser<'i, '_>) -> Result<Self, ParseError<'i, ()>> {
        let mut modifiers = Self::default();
        while let Ok((modifier, has_arguments)) = input.try_parse(Modifier::parse) {
            let contents = if has_arguments {
                input.parse_nested_block(|p| condition_text(p, 0))?
            } else {
                String::new()
            };
            let valid = !has_arguments || modifier.accepts(&contents);
            if !valid || modifiers.slot(modifier).replace(contents).is_some() {
                return Err(input.new_custom_error(()));
            }
        }
        Ok(modifiers)
    }

    fn slot(&mut self, modifier: Modifier) -> &mut Option<String> {
        match modifier {
            Modifier::Layer => &mut self.layer,
            Modifier::Scope => &mut self.scope,
            Modifier::Supports => &mut self.supports,
        }
    }
}

impl Modifier {
    /// A modifier's name, and whether its arguments follow. Only `supports` needs them.
    fn parse<'i>(input: &mut Parser<'i, '_>) -> Result<(Self, bool), ParseError<'i, ()>> {
        let (name, has_arguments) = match input.next()?.clone() {
            Token::Ident(name) => (name, false),
            Token::Function(name) => (name, true),
            _ => return Err(input.new_custom_error(())),
        };
        if name.eq_ignore_ascii_case("layer") {
            Ok((Self::Layer, has_arguments))
        } else if name.eq_ignore_ascii_case("scope") {
            Ok((Self::Scope, has_arguments))
        } else if has_arguments && name.eq_ignore_ascii_case("supports") {
            Ok((Self::Supports, has_arguments))
        } else {
            Err(input.new_custom_error(()))
        }
    }

    fn accepts(self, arguments: &str) -> bool {
        match self {
            Self::Layer => parse_layer_name(arguments).is_some(),
            Self::Scope => super::stylesheet::import_scope_prelude(arguments).is_some(),
            // `supports()` accepts either a full supports condition or a bare
            // declaration, whose parentheses are implied by Cascade 6. A
            // syntactically valid but unsupported feature is still an import;
            // it simply does not fetch or apply the child sheet.
            Self::Supports => {
                !arguments.is_empty()
                    && (super::supports::supports_condition_valid(arguments)
                        || super::supports::supports_import_declaration_valid(arguments))
            }
        }
    }
}

// Preserve token boundaries and quoted values while removing comments, including those
// inside parenthesized media/supports expressions. Raw substring matching cannot do this.
fn condition_text<'i, 't>(
    input: &mut Parser<'i, 't>,
    depth: usize,
) -> Result<String, ParseError<'i, ()>> {
    if depth >= crate::limits::MAX_CSS_NESTING_DEPTH {
        return Err(input.new_custom_error(()));
    }
    let mut output = String::new();
    while !input.is_exhausted() {
        let token = input.next_including_whitespace_and_comments()?.clone();
        if matches!(token, Token::Comment(_)) {
            output.push(' ');
            continue;
        }
        output.push_str(&token.to_css_string());
        if let Some(close) = closing_bracket(&token) {
            output.push_str(&input.parse_nested_block(|p| condition_text(p, depth + 1))?);
            output.push(close);
        }
    }
    Ok(output.trim().to_string())
}

impl<'i> QualifiedRuleParser<'i> for ImportParser<'_> {
    type Prelude = ();
    type QualifiedRule = Option<Import>;
    type Error = ();
    fn parse_prelude<'t>(&mut self, input: &mut Parser<'i, 't>) -> Result<(), ParseError<'i, ()>> {
        self.closed.set(true);
        Err(input.new_custom_error(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn environment() -> MediaEnvironment {
        MediaEnvironment::new(800.0, 600.0, 1.0, false)
    }
    #[test]
    fn imports_obey_token_boundaries_order_and_escaping() {
        let imports = parse(
            r#"@charset "UTF-8"; /* @import 'ignored'; */
            @layer base, theme; @IMPORT url("a\2e css"); @import 'b.css' screen;
            p{content:"@import 'fake';"} @import 'too-late.css';"#,
        );
        assert_eq!(
            imports.iter().map(|i| i.href.as_str()).collect::<Vec<_>>(),
            ["a.css", "b.css"]
        );
        assert!(imports.iter().all(|i| i.matches(environment())));
        assert!(parse("@media screen { @import 'nested.css'; } @import 'late';").is_empty());
        assert!(parse("@layer foo {} @import 'late';").is_empty());
    }
    #[test]
    fn media_and_supports_are_evaluated_without_fetching_false_branches() {
        let imports = parse(
            "@import 'a' supports(display: flex) screen; @import 'b' print; @import 'c' supports(bogus: nope); @import 'd' layer(theme);",
        );
        assert_eq!(imports.len(), 4);
        assert_eq!(
            imports
                .iter()
                .map(|i| i.matches(environment()))
                .collect::<Vec<_>>(),
            [true, false, false, true]
        );
        assert_eq!(parse("@import url(bad url); @import 'good';").len(), 1);
    }

    #[test]
    fn layer_statements_can_precede_and_separate_imports() {
        let source =
            "@layer base, theme; @import 'a.css' layer(theme); @layer later; @import 'b.css';";
        let imports = parse(source);
        assert_eq!(imports.len(), 2);
        assert_eq!(imports[0].preceding_layers.len(), 2);
        assert_eq!(imports[0].layer.as_deref(), Some("theme"));
        assert_eq!(imports[1].preceding_layers.len(), 1);
        assert_eq!(imports[1].href, "b.css");
        assert!(parse("@import 'a'; @layer valid; p{} @import 'invalid';").len() == 1);
    }
}
