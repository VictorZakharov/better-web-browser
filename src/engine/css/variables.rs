//! Custom-property cascade and var() and env() substitution.

use super::*;
mod environment;
mod memo;
mod substitution;
use memo::Substitution;
pub(super) use memo::SubstitutionMemo;
use substitution::{
    Reference, substitute_and_report, substitute_component_values, substitute_variable_references,
};

const MAX_CACHED_LITERAL_BYTES: usize = 4 * 1024;
/// All the custom properties of one element that contain references, once substituted. Short
/// declarations can expand to a megabyte each.
const MAX_RESOLVED_BYTES: usize = 4 * 1024 * 1024;

impl Declaration {
    fn prepared_literal(&self) -> Option<&str> {
        self.literal_value
            .get_or_init(|| {
                if self.value.len() > MAX_CACHED_LITERAL_BYTES {
                    return None;
                }
                let mut input = ParserInput::new(&self.value);
                let mut parser = Parser::new(&mut input);
                // Tokenize, including escaped function names and nested blocks. A var() at any
                // depth requires the element's current custom properties, never a cached result.
                // https://www.w3.org/TR/css-variables-1/#using-variables
                substitute_component_values(&mut parser, None, &mut Vec::new(), 0)
                    .filter(|value| value.len() <= MAX_CACHED_LITERAL_BYTES)
            })
            .as_deref()
    }
}

pub(super) fn apply_custom_properties(
    style: &mut ComputedStyle,
    declarations: &[Declaration],
    parent: Option<&ComputedStyle>,
    layer_start: &ComputedStyle,
) {
    for declaration in declarations
        .iter()
        .filter(|declaration| declaration.name.starts_with("--"))
    {
        cascade::style_reads::note_variables(None);
        let value = declaration.value.trim();
        if value.eq_ignore_ascii_case("initial") {
            Arc::make_mut(&mut style.custom_properties).remove(&declaration.name);
        } else if value.eq_ignore_ascii_case("revert-layer") {
            if let Some(value) = layer_start
                .custom_properties
                .get(&declaration.name)
                .cloned()
            {
                Arc::make_mut(&mut style.custom_properties).insert(declaration.name.clone(), value);
            } else {
                Arc::make_mut(&mut style.custom_properties).remove(&declaration.name);
            }
        } else if value.eq_ignore_ascii_case("inherit")
            || value.eq_ignore_ascii_case("unset")
            || value.eq_ignore_ascii_case("revert")
        {
            if let Some(value) = parent
                .and_then(|parent| parent.custom_properties.get(&declaration.name))
                .cloned()
            {
                Arc::make_mut(&mut style.custom_properties).insert(declaration.name.clone(), value);
            } else {
                Arc::make_mut(&mut style.custom_properties).remove(&declaration.name);
            }
        } else {
            Arc::make_mut(&mut style.custom_properties)
                .insert(declaration.name.clone(), declaration.value.clone());
        }
    }
}

/// Substitutes the references in the custom properties that this element declares. Their
/// computed values are what descendants inherit, so `--b: var(--a)` on the root keeps the root's
/// `--a` where a descendant sets another one. One that cannot be substituted has no value.
/// https://drafts.csswg.org/css-variables-1/#substitute-in-properties
pub(super) fn resolve_own_custom_properties<'a>(
    style: &mut ComputedStyle,
    declarations: impl Iterator<Item = &'a Declaration>,
) {
    let mut specified = None;
    let mut resolved_bytes = 0;
    for declaration in
        declarations.filter(|item| item.name.starts_with("--") && item.has_variable_reference())
    {
        let specified = specified.get_or_insert_with(|| Arc::clone(&style.custom_properties));
        // A later declaration of the same property may have won.
        if specified.get(&declaration.name) != Some(&declaration.value) {
            continue;
        }
        let substitution = declaration.substitute(specified);
        let properties = Arc::make_mut(&mut style.custom_properties);
        if let Substitution::Valid(value) = substitution
            && resolved_bytes + value.len() <= MAX_RESOLVED_BYTES
        {
            resolved_bytes += value.len();
            properties.insert(declaration.name.clone(), value.to_string());
        } else {
            properties.remove(&declaration.name);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct DeclarationContext<'a> {
    pub(super) parent: Option<&'a ComputedStyle>,
    pub(super) lower_origin: &'a ComputedStyle,
    pub(super) layer_start: &'a ComputedStyle,
    pub(super) base_url: &'a str,
    pub(super) viewport_width: f32,
    pub(super) viewport_height: f32,
}

pub(super) fn apply_resolved_declaration(
    style: &mut ComputedStyle,
    declaration: &Declaration,
    context: DeclarationContext<'_>,
) {
    apply_scoped_declaration(style, declaration, context, None);
}

pub(super) fn apply_scoped_declaration(
    style: &mut ComputedStyle,
    declaration: &Declaration,
    context: DeclarationContext<'_>,
    name_scope: Option<crate::engine::dom::NodeId>,
) {
    if declaration.name.starts_with("--") {
        return;
    }
    let substituted;
    let value = if let Some(literal) = declaration.prepared_literal() {
        literal
    } else {
        match declaration.substitute(&style.custom_properties) {
            Substitution::Valid(value) => {
                substituted = value;
                &*substituted
            }
            Substitution::Unresolved if !declaration.has_variable_reference() => return,
            Substitution::Unresolved | Substitution::Invalid => {
                apply_declaration(style, (&declaration.name, "unset"), context);
                return;
            }
        }
    };
    // CSS-wide keywords copy the source's scope. Literal names and var() results instead
    // refer to the scope of their winning declaration, not the animated element's scope.
    // https://drafts.csswg.org/css-scoping-1/#shadow-names
    let assigns_names = matches!(declaration.name.as_str(), "animation" | "animation-name")
        && super::values::animations::apply(
            &mut (*style.animation).clone(),
            &declaration.name,
            value,
        );
    apply_declaration(style, (&declaration.name, value), context);
    if assigns_names {
        Arc::make_mut(&mut style.animation).name_scope = name_scope;
    }
}

impl ComputedStyle {
    /// Replaces each `var()` with this element's value. None when one has neither value nor fallback.
    pub(crate) fn resolve_variables(&self, value: &str) -> Option<String> {
        substitute_variables(value, &self.custom_properties)
    }
}

pub(super) fn substitute_variables(
    value: &str,
    custom_properties: &HashMap<String, String>,
) -> Option<String> {
    if value.contains('(') {
        cascade::style_reads::note_variables(None);
    }
    substitute_variable_references(value, custom_properties, &mut Vec::new(), 0)
}

/// Returns true when a declaration value contains at least one syntactically valid `var()` or
/// `env()`.
///
/// A declaration containing such a reference is valid at parse time even when the referenced
/// variable is absent or its eventual substitution would not match the property's grammar. CSS
/// Conditional Rules therefore needs syntax validation without resolving the reference. See CSS
/// Variables §3, CSS Environment Variables §2 and CSS Conditional Rules §6.
pub(super) fn contains_valid_variable_reference(value: &str) -> bool {
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    let mut found = false;
    validate_variable_references(&mut parser, &mut found, 0).is_ok() && found
}

fn validate_variable_references<'i>(
    parser: &mut Parser<'i, '_>,
    found: &mut bool,
    depth: usize,
) -> Result<(), cssparser::ParseError<'i, ()>> {
    if depth > 32 {
        return Err(parser.new_custom_error(()));
    }
    while !parser.is_exhausted() {
        let token = parser.next_including_whitespace_and_comments()?.clone();
        if let Some(reference) = Reference::of(&token) {
            *found = true;
            parser.parse_nested_block(|nested| {
                if reference.skip_to_fallback(nested)? {
                    validate_variable_references(nested, found, depth + 1)?;
                }
                Ok(())
            })?;
        } else if substitution::opens_block(&token) {
            parser.parse_nested_block(|nested| {
                validate_variable_references(nested, found, depth + 1)
            })?;
        } else if never_valid(&token) {
            return Err(parser.new_custom_error(()));
        }
    }
    Ok(())
}

fn never_valid(token: &Token<'_>) -> bool {
    matches!(
        token,
        Token::BadUrl(_)
            | Token::BadString(_)
            | Token::CloseParenthesis
            | Token::CloseSquareBracket
            | Token::CloseCurlyBracket
            | Token::Semicolon
    )
}

#[cfg(test)]
mod literal_tests;
