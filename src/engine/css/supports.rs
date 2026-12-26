//! CSS Conditional Rules feature-query evaluation.

use super::properties::{Candidate, property};
use super::*;
mod condition;
mod selector;
pub(super) use condition::property_value as normalized_property_tokens;
#[cfg(test)]
mod tests;

/// Evaluate CSS Conditional Rules queries against features the engine actually implements.
/// https://drafts.csswg.org/css-conditional-3/#at-supports
/// https://drafts.csswg.org/css-conditional-4/#at-supports
pub(crate) fn supports_matches(prelude: &str) -> bool {
    let condition = super::at_rule_prelude(prelude.trim(), "supports")
        .unwrap_or(prelude)
        .trim();
    condition::evaluate(condition)
}

/// Check the syntax of a `<supports-condition>` independently of whether its features exist.
/// An unknown but well-formed feature can evaluate false while remaining a valid import modifier.
pub(crate) fn supports_condition_valid(prelude: &str) -> bool {
    condition::valid(prelude)
}

/// Check the bare `<declaration>` alternative accepted inside `@import ... supports()`.
pub(crate) fn supports_import_declaration_valid(prelude: &str) -> bool {
    condition::declaration_valid(prelude)
}

/// Evaluate the two-argument CSS.supports(property, value) overload. Unlike a declaration-form
/// feature query, its property name is used literally and its value cannot carry `!important`.
/// https://drafts.csswg.org/css-conditional-3/#the-css-namespace
pub(crate) fn supports_declaration_value(property: &str, value: &str) -> bool {
    declaration_value(property, value, false)
}

// CSSOM must not discard implemented declarations merely because a capability
// query deliberately declines the property's incomplete rendering contract.
// Properties without a complete value validator retain native token validation;
// this is not grounds for returning true from CSS.supports().
pub(crate) fn cssom_declaration_value(property: &str, value: &str) -> bool {
    declaration_value(property, value, true)
}

fn declaration_value(property: &str, value: &str, preserve_unclassified: bool) -> bool {
    let mut input = ParserInput::new(property);
    let mut parser = Parser::new(&mut input);
    let Ok(Token::Ident(name)) = parser.next_including_whitespace_and_comments().cloned() else {
        return false;
    };
    if name.as_ref() != property || !parser.is_exhausted() {
        return false;
    }
    let Some(value) = condition::property_value(value) else {
        return false;
    };
    declaration(property, value.trim(), preserve_unclassified)
}

pub(crate) fn supports_property(name: &str) -> bool {
    // 2D transforms render; perspective/filter and the full native-control
    // appearance contract remain incomplete and must not select author branches.
    !rendering_incomplete(name) && super::css_wide::is_supported_property(name)
}

fn rendering_incomplete(name: &str) -> bool {
    property(name).is_some_and(|property| property.rendering_incomplete)
}

fn supports_declaration(property: &str, value: &str) -> bool {
    declaration(property, value, false)
}

pub(super) fn declaration(name: &str, value: &str, keep_incomplete: bool) -> bool {
    let priority = value.trim_end().to_ascii_lowercase();
    if name.is_empty() || priority.ends_with("!important") {
        return false;
    }
    if name.starts_with("--") {
        return name.len() > 2;
    }
    if value.is_empty() {
        return false;
    }
    let name = name.to_ascii_lowercase();
    if let Some(mapping) = properties::logical::mapping(&name, Direction::Ltr) {
        // A flow-relative property accepts what its physical longhands accept.
        return properties::logical::values(value, mapping.pair).is_some_and(|values| {
            let mut sides = mapping.sides.iter().zip(values);
            sides.all(|(side, value)| declaration(side, value, keep_incomplete))
        });
    }
    if !keep_incomplete && rendering_incomplete(&name) {
        return false;
    }
    // A supported property with a syntactically valid var() reference is valid at parse time.
    // Its computed value may still become invalid after substitution; CSS.supports() must not
    // resolve variables or use the property's final-value parser for this case.
    // https://www.w3.org/TR/css-variables-1/#using-variables
    if supports_property(&name) && variables::contains_valid_variable_reference(value) {
        return true;
    }
    if super::css_wide::supports_css_wide_keyword(&name, value) {
        return true;
    }
    property(&name).is_some_and(|property| {
        property.accepts_value(&Candidate {
            name: &name,
            value: &value.to_ascii_lowercase(),
            authored: value,
            keep_incomplete,
        })
    })
}

/// Verify a simple value's CSS token boundary before handing it to property-specific parsing.
/// `25 %` is two tokens, not a percentage token, even if a string-oriented parser accepts it.
/// `calc()` is validated by its own expression parser instead of this single-token check.
pub(super) fn single_component_or_calc(value: &str) -> bool {
    if parse_length(value).is_some()
        || super::value_parser::math::number_expression(value).is_some()
    {
        return true;
    }
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    parser.next().is_ok() && parser.is_exhausted()
}
