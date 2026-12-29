//! Functional pseudo-classes and their argument selector lists.

use super::*;
use cssparser::{Parser, ParserInput};

#[allow(clippy::too_many_arguments)]
pub(super) fn parse_functional_pseudo(
    name: &str,
    argument: &str,
    depth: usize,
    parent: Option<&[Selector]>,
    parent_specificity: Option<Specificity>,
    inside_has: bool,
    compound: &mut CompoundSelector,
    specificity: &mut Specificity,
) -> Option<()> {
    match name {
        "is" | "where" | "not" => parse_selector_list_pseudo(
            name,
            argument,
            depth,
            parent,
            parent_specificity,
            inside_has,
            compound,
            specificity,
        )?,
        "has" if !inside_has => parse_has(
            argument,
            depth,
            parent,
            parent_specificity,
            compound,
            specificity,
        )?,
        "lang" => {
            compound.languages.push(parse_language_ranges(argument)?);
            specificity.classes = specificity.classes.saturating_add(1);
        }
        "dir" => {
            compound.directions.push(parse_text_direction(argument)?);
            specificity.classes = specificity.classes.saturating_add(1);
        }
        "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
            let (nth, filter_specificity) = structural::parse_nth_selector(
                name,
                argument,
                depth,
                parent,
                parent_specificity,
                inside_has,
            )?;
            specificity.classes = specificity.classes.saturating_add(1);
            add_specificity(specificity, filter_specificity);
            compound.nth.push(nth);
        }
        // Unknown functions are invalid selectors, not merely nonmatching ones.
        _ => return None,
    }
    Some(())
}

fn parse_language_range(source: &str) -> Option<String> {
    let mut tokenizer = ParserInput::new(source);
    let mut parser = Parser::new(&mut tokenizer);
    let value = parser.expect_ident_or_string().ok()?.to_string();
    parser.is_exhausted().then_some(value)
}

#[allow(clippy::too_many_arguments)]
fn parse_selector_list_pseudo(
    name: &str,
    argument: &str,
    depth: usize,
    parent: Option<&[Selector]>,
    parent_specificity: Option<Specificity>,
    inside_has: bool,
    compound: &mut CompoundSelector,
    specificity: &mut Specificity,
) -> Option<()> {
    let parts = split_css_top_level(argument, ',')
        .map(str::trim)
        .collect::<Vec<_>>();
    let forgiving = name != "not";
    let selectors = parts
        .iter()
        .filter(|part| !part.is_empty())
        .map(|part| {
            // A member that can never match, such as `:active`, still counts in `:not()`: it
            // excludes nothing. Elsewhere it contributes nothing and is left out.
            parse_selector_with_depth(part, depth + 1, parent, parent_specificity, inside_has)
                .filter(|selector| !forgiving || selector_is_supported(selector))
        })
        .collect::<Vec<_>>();
    if !forgiving
        && (parts.is_empty()
            || parts.iter().any(|part| part.is_empty())
            || selectors.iter().any(Option::is_none))
    {
        return None;
    }
    let selectors = selectors.into_iter().flatten().collect::<Vec<_>>();
    if selectors.is_empty() {
        compound.never_matches = true;
    } else {
        if name != "where" {
            add_specificity(
                specificity,
                selectors
                    .iter()
                    .map(|selector| selector.specificity)
                    .max()
                    .unwrap_or_default(),
            );
        }
        let kind = match name {
            "is" => FunctionalSelectorKind::Is,
            "where" => FunctionalSelectorKind::Where,
            _ => FunctionalSelectorKind::Not,
        };
        compound
            .functional
            .push(FunctionalSelector { kind, selectors });
    }
    Some(())
}

fn parse_has(
    argument: &str,
    depth: usize,
    parent: Option<&[Selector]>,
    parent_specificity: Option<Specificity>,
    compound: &mut CompoundSelector,
    specificity: &mut Specificity,
) -> Option<()> {
    let mut relatives = Vec::new();
    let mut argument_specificity = Specificity::default();
    for part in split_css_top_level(argument, ',') {
        let (relative, member_specificity) =
            parse_relative_selector(part.trim(), depth, parent, parent_specificity)?;
        argument_specificity = argument_specificity.max(member_specificity);
        relatives.push(relative);
    }
    if relatives.is_empty() {
        return None;
    }
    // The synthetic :scope anchor contributes zero to :has() specificity.
    add_specificity(specificity, argument_specificity);
    compound.has.push(relatives);
    Some(())
}

fn parse_relative_selector(
    part: &str,
    depth: usize,
    parent: Option<&[Selector]>,
    parent_specificity: Option<Specificity>,
) -> Option<(RelativeSelector, Specificity)> {
    if part.is_empty() {
        return None;
    }
    let explicit_scope = part.strip_prefix(":scope").filter(|tail| {
        tail.is_empty()
            || tail.starts_with(char::is_whitespace)
            || tail.starts_with(['>', '+', '~', ':', '.', '#', '['])
    });
    let source = if explicit_scope.is_some() {
        part.to_string()
    } else {
        format!(":scope {part}")
    };
    let selector = parse_selector_with_depth(&source, depth + 1, parent, parent_specificity, true)?;
    let mut specificity = selector.specificity;
    if explicit_scope.is_none() {
        specificity.classes = specificity.classes.saturating_sub(1);
    }
    let search = relative_search(explicit_scope.unwrap_or(part).trim_start(), &selector);
    Some((RelativeSelector { selector, search }, specificity))
}

/// Where the subject of a relative selector can be. A chain of sibling combinators only reaches
/// siblings, and a chain of `+` only the sibling at its length, so neither search needs to visit
/// descendants.
fn relative_search(relative: &str, selector: &Selector) -> RelativeSearch {
    let combinators = &*selector.combinators;
    let is_adjacent = |combinator: &Combinator| matches!(combinator, Combinator::AdjacentSibling);
    let is_sibling = |combinator: &Combinator| {
        is_adjacent(combinator) || matches!(combinator, Combinator::GeneralSibling)
    };
    match relative.as_bytes().first() {
        Some(b'>') if selector.compounds.len() == 2 => RelativeSearch::Children,
        Some(b'+') if combinators.iter().all(is_adjacent) => {
            RelativeSearch::SiblingAt(combinators.len())
        }
        Some(b'+' | b'~') if combinators.iter().all(is_sibling) => RelativeSearch::LaterSiblings,
        Some(b'+' | b'~') => RelativeSearch::FollowingSiblings,
        _ => RelativeSearch::Descendants,
    }
}

fn add_specificity(into: &mut Specificity, argument: Specificity) {
    into.ids = into.ids.saturating_add(argument.ids);
    into.classes = into.classes.saturating_add(argument.classes);
    into.tags = into.tags.saturating_add(argument.tags);
}

fn parse_language_ranges(argument: &str) -> Option<Vec<String>> {
    let ranges = split_css_top_level(argument, ',').map(parse_language_range);
    let ranges = ranges.collect::<Option<Vec<_>>>()?;
    (!ranges.is_empty()).then_some(ranges)
}

fn parse_text_direction(argument: &str) -> Option<TextDirection> {
    match argument.to_ascii_lowercase().as_str() {
        "ltr" => Some(TextDirection::Ltr),
        "rtl" => Some(TextDirection::Rtl),
        _ => None,
    }
}
