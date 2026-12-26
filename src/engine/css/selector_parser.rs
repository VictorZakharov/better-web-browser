//! Selector tokenization and parsing.

use super::*;
mod attributes;
mod functionals;
mod ident;
mod structural;
mod tokens;
pub(super) use attributes::parse_attribute_selector;
pub(super) use ident::parse_identifier as parse_css_identifier;
use tokens::selector_tokens;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PseudoElement {
    Before,
    After,
    Placeholder,
}

pub(super) fn parse_style_rule_selector(input: &str) -> Option<(Selector, Option<PseudoElement>)> {
    parse_style_rule_selector_with_parent(input, None, None)
}

pub(super) fn parse_style_rule_selector_with_parent(
    input: &str,
    parent: Option<&[Selector]>,
    parent_specificity: Option<Specificity>,
) -> Option<(Selector, Option<PseudoElement>)> {
    let input = trim_selector(input);
    let lower = input.to_ascii_lowercase();
    let (origin, pseudo) = [
        ("::before", PseudoElement::Before),
        ("::after", PseudoElement::After),
        ("::placeholder", PseudoElement::Placeholder),
        (":before", PseudoElement::Before),
        (":after", PseudoElement::After),
    ]
    .into_iter()
    .find_map(|(suffix, pseudo)| {
        lower
            .strip_suffix(suffix)
            .map(|origin| (&input[..origin.len()], pseudo))
    })
    .map_or((input, None), |(origin, pseudo)| (origin, Some(pseudo)));
    let origin = if origin.trim().is_empty() {
        "*"
    } else {
        trim_selector(origin)
    };
    let mut selector = if let Some(parent) = parent {
        let source = if contains_nesting_selector(origin) {
            origin.to_string()
        } else {
            format!("& {origin}")
        };
        parse_selector_with_depth(&source, 0, Some(parent), parent_specificity, false)?
    } else {
        parse_selector(origin)?
    };
    if pseudo.is_some() {
        selector.specificity.tags = selector.specificity.tags.saturating_add(1);
    }
    Some((selector, pseudo))
}

/// Trims surrounding whitespace except an escaped trailing one: `#\ ` names the id " "
/// (CSS Syntax 3 §4.3.7, an escape consumes the code point after the backslash).
pub(super) fn trim_selector(input: &str) -> &str {
    let start = input.trim_start();
    let trimmed = start.trim_end();
    let backslashes = trimmed
        .bytes()
        .rev()
        .take_while(|byte| *byte == b'\\')
        .count();
    match start[trimmed.len()..].chars().next() {
        Some(escaped) if backslashes % 2 == 1 => &start[..trimmed.len() + escaped.len_utf8()],
        _ => trimmed,
    }
}

pub(super) fn parse_selector(input: &str) -> Option<Selector> {
    parse_selector_with_depth(input, 0, None, None, false)
}

fn contains_nesting_selector(input: &str) -> bool {
    let mut quote = None;
    let mut cursor = 0;
    while let Some(character) = ident::next_char(input, cursor) {
        if character == '\\'
            && let Some((_, end)) = ident::consume_escape(input, cursor)
        {
            cursor = end;
            continue;
        }
        match (quote, character) {
            (Some(active), candidate) if candidate == active => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, '&') => return true,
            _ => {}
        }
        cursor += character.len_utf8();
    }
    false
}

// Functional selector lists are recursive. Bound parsing to avoid unbounded work on hostile CSS.
fn parse_selector_with_depth(
    input: &str,
    depth: usize,
    parent: Option<&[Selector]>,
    parent_specificity: Option<Specificity>,
    inside_has: bool,
) -> Option<Selector> {
    if depth > 8 {
        return None;
    }
    let mut chain = CompoundChain::default();
    for token in selector_tokens(input) {
        match token {
            SelectorToken::Compound(text) => {
                let (compound, specificity) = parse_compound_selector_with_depth(
                    &text,
                    depth,
                    parent,
                    parent_specificity,
                    inside_has,
                )?;
                chain.push(compound, specificity);
            }
            SelectorToken::Combinator(combinator) => chain.join(combinator)?,
        }
    }
    chain.finish()
}

#[derive(Default)]
struct CompoundChain {
    compounds: Vec<CompoundSelector>,
    combinators: Vec<Combinator>,
    specificity: Specificity,
    /// The last token was a combinator.
    joined: bool,
}

impl CompoundChain {
    fn push(&mut self, compound: CompoundSelector, specificity: Specificity) {
        if !self.compounds.is_empty() && !self.joined {
            self.combinators.push(Combinator::Descendant);
        }
        self.compounds.push(compound);
        self.specificity.ids += specificity.ids;
        self.specificity.classes += specificity.classes;
        self.specificity.tags += specificity.tags;
        self.joined = false;
    }

    fn join(&mut self, combinator: Combinator) -> Option<()> {
        if self.compounds.is_empty() || self.joined {
            return None;
        }
        self.combinators.push(combinator);
        self.joined = true;
        Some(())
    }

    fn finish(self) -> Option<Selector> {
        if self.compounds.is_empty() || self.joined {
            return None;
        }
        Some(Selector {
            ancestor_keys: super::selector_match::AncestorFilter::required_keys(
                &self.compounds,
                &self.combinators,
            ),
            compounds: std::rc::Rc::new(self.compounds),
            combinators: std::rc::Rc::new(self.combinators),
            specificity: self.specificity,
        })
    }
}

pub(super) enum SelectorToken {
    Compound(String),
    Combinator(Combinator),
}

fn parse_compound_selector_with_depth(
    input: &str,
    depth: usize,
    parent: Option<&[Selector]>,
    parent_specificity: Option<Specificity>,
    inside_has: bool,
) -> Option<(CompoundSelector, Specificity)> {
    let mut parser = CompoundParser {
        input,
        cursor: 0,
        depth,
        parent,
        parent_specificity,
        inside_has,
        compound: CompoundSelector::default(),
        specificity: Specificity::default(),
    };
    parser.parse_type();
    while parser.cursor < input.len() {
        parser.parse_simple()?;
    }
    Some((parser.compound, parser.specificity))
}

struct CompoundParser<'a> {
    input: &'a str,
    cursor: usize,
    depth: usize,
    parent: Option<&'a [Selector]>,
    parent_specificity: Option<Specificity>,
    inside_has: bool,
    compound: CompoundSelector,
    specificity: Specificity,
}

impl CompoundParser<'_> {
    fn byte(&self, offset: usize) -> Option<u8> {
        self.input.as_bytes().get(self.cursor + offset).copied()
    }

    fn parse_type(&mut self) {
        if self.byte(0) == Some(b'*') {
            self.cursor = 1;
        } else if let Some((tag, end)) = ident::parse_identifier(self.input, 0) {
            self.compound.tag = Some(tag.to_ascii_lowercase());
            self.specificity.tags += 1;
            self.cursor = end;
        }
    }

    fn parse_simple(&mut self) -> Option<()> {
        match self.byte(0)? {
            b'&' => self.parse_nesting(),
            b'#' => {
                let id = self.identifier()?;
                self.compound.id = Some(id);
                self.specificity.ids += 1;
            }
            b'.' => {
                let class = self.identifier()?;
                self.compound.classes.push(class);
                self.specificity.classes += 1;
            }
            b':' if self.byte(1) == Some(b':') => return None,
            b':' => {
                let name = self.identifier()?.to_ascii_lowercase();
                if self.byte(0) == Some(b'(') {
                    self.parse_function(&name)?;
                } else {
                    self.parse_pseudo_class(&name)?;
                }
            }
            b'[' => {
                let end = tokens::find_attribute_end(self.input, self.cursor)?;
                let attribute = parse_attribute_selector(&self.input[self.cursor + 1..end])?;
                self.compound.attributes.push(attribute);
                self.specificity.classes += 1;
                self.cursor = end + 1;
            }
            _ => return None,
        }
        Some(())
    }

    /// The name after a one-byte prefix.
    fn identifier(&mut self) -> Option<String> {
        let (name, end) = ident::parse_identifier(self.input, self.cursor + 1)?;
        self.cursor = end;
        Some(name)
    }

    fn parse_nesting(&mut self) {
        self.cursor += 1;
        let Some(parent) = self.parent else {
            // CSS Nesting: a top-level `&` is :scope with zero specificity.
            let scope = PseudoClasses::of(&[PseudoClass::Scope]);
            self.compound.pseudo_classes.insert(scope);
            return;
        };
        if parent.is_empty() {
            self.compound.never_matches = true;
            return;
        }
        let added = self.parent_specificity.unwrap_or_else(|| {
            let specificities = parent.iter().map(|selector| selector.specificity);
            specificities.max().unwrap_or_default()
        });
        let total = &mut self.specificity;
        total.ids = total.ids.saturating_add(added.ids);
        total.classes = total.classes.saturating_add(added.classes);
        total.tags = total.tags.saturating_add(added.tags);
        self.compound.functional.push(FunctionalSelector {
            kind: FunctionalSelectorKind::Is,
            selectors: parent.to_vec(),
        });
    }

    fn parse_function(&mut self, name: &str) -> Option<()> {
        let end = find_matching_parenthesis(self.input, self.cursor)?;
        functionals::parse_functional_pseudo(
            name,
            self.input[self.cursor + 1..end].trim(),
            self.depth,
            self.parent,
            self.parent_specificity,
            self.inside_has,
            &mut self.compound,
            &mut self.specificity,
        )?;
        self.cursor = end + 1;
        Some(())
    }

    fn parse_pseudo_class(&mut self, name: &str) -> Option<()> {
        self.specificity.classes += 1;
        if matches!(name, "active" | "focus-visible") {
            self.compound.never_matches = true;
        } else {
            // An unknown pseudo-class invalidates an unforgiving selector list.
            // Known but unimplemented pseudos above stay syntactically valid.
            let classes = PseudoClasses::named(name)?;
            self.compound.pseudo_classes.insert(classes);
        }
        Some(())
    }
}

pub(super) fn selector_is_supported(selector: &Selector) -> bool {
    selector.compounds.iter().all(|compound| {
        !compound.never_matches
            && compound
                .has
                .iter()
                .flatten()
                .all(|relative| selector_is_supported(&relative.selector))
            && compound
                .nth
                .iter()
                .flat_map(|nth| &nth.filter)
                .all(selector_is_supported)
            && compound
                .functional
                .iter()
                .all(|function| function.selectors.iter().all(selector_is_supported))
    })
}

#[cfg(test)]
#[path = "selector_parser_tests.rs"]
mod tests;
