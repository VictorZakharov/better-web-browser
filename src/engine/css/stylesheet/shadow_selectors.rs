//! Shadow-tree selectors targeting the host or slot-assigned elements.
//! https://drafts.csswg.org/css-shadow-1/#shadow-dom-and-selectors

use super::{NodeId, RuleScope, Unquoted, find_matching_parenthesis};

pub(super) struct ScopedSelector<'a> {
    pub(super) source: &'a str,
    pub(super) scope: RuleScope,
    pub(super) host_condition: Option<&'a str>,
    pub(super) host_context: bool,
    pub(super) slotted_origin: Option<&'a str>,
    pub(super) slotted_host_child: bool,
}

impl<'a> ScopedSelector<'a> {
    fn new(source: &'a str, scope: RuleScope, host_condition: Option<&'a str>) -> Self {
        Self {
            source,
            scope,
            host_condition,
            host_context: false,
            slotted_origin: None,
            slotted_host_child: false,
        }
    }
}

pub(super) fn scoped_selector(selector: &str, scope: RuleScope) -> Option<ScopedSelector<'_>> {
    let RuleScope::Shadow(root) = scope else {
        return Some(ScopedSelector::new(selector, scope, None));
    };
    if let Some(start) = top_level_pseudo_element(selector, SLOTTED) {
        return slotted_selector(selector, start, root);
    }
    if starts_with_name(selector, HOST_CONTEXT) {
        return host_context_selector(selector, root);
    }
    if starts_with_name(selector, HOST) {
        let remainder = &selector[HOST.len()..];
        if !remainder.starts_with('(') {
            return host_selector("*", remainder, root);
        }
        let (condition, remainder) = function_argument(selector, HOST.len())?;
        return host_selector(condition, remainder, root);
    }
    // Unsupported shadow-specific selector forms must not become ordinary
    // document selectors and style nodes outside the shadow tree.
    if has_unhandled_shadow_pseudo(selector) {
        return None;
    }
    Some(ScopedSelector::new(selector, scope, None))
}

const SLOTTED: &str = "::slotted";
const HOST: &str = ":host";
const HOST_CONTEXT: &str = ":host-context";

fn starts_with_name(source: &str, name: &str) -> bool {
    source
        .get(..name.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(name))
}

/// The non-empty argument of a function whose parenthesis is at `open`, and what follows it.
fn function_argument(selector: &str, open: usize) -> Option<(&str, &str)> {
    if selector.as_bytes().get(open) != Some(&b'(') {
        return None;
    }
    let close = find_matching_parenthesis(selector, open)?;
    let argument = selector[open + 1..close].trim();
    (!argument.is_empty()).then(|| (argument, &selector[close + 1..]))
}

fn slotted_selector(selector: &str, start: usize, root: NodeId) -> Option<ScopedSelector<'_>> {
    let (argument, remainder) = function_argument(selector, start + SLOTTED.len())?;
    if !remainder.is_empty() {
        // Tree-abiding pseudo-elements after ::slotted() are a separate slice.
        return None;
    }
    let origin = selector[..start].trim();
    let origin = if origin.is_empty() { "*" } else { origin };
    let origin = scoped_selector(origin, RuleScope::Shadow(root))?;
    if matches!(origin.scope, RuleScope::Host(_) | RuleScope::Slotted(_)) {
        return None;
    }
    Some(ScopedSelector {
        source: argument,
        scope: RuleScope::Slotted(root),
        host_condition: origin.host_condition,
        host_context: origin.host_context,
        slotted_origin: Some(origin.source),
        slotted_host_child: matches!(origin.scope, RuleScope::HostChild(_)),
    })
}

fn host_context_selector(selector: &str, root: NodeId) -> Option<ScopedSelector<'_>> {
    let (condition, remainder) = function_argument(selector, HOST_CONTEXT.len())?;
    let mut parsed = if remainder.is_empty() {
        ScopedSelector::new("*", RuleScope::Host(root), Some(condition))
    } else {
        host_selector(condition, remainder, root)?
    };
    parsed.host_context = true;
    Some(parsed)
}

/// Finds a pseudo-element outside attribute values and the arguments of functional selectors,
/// which are ordinary text here.
pub(super) fn top_level_pseudo_element(selector: &str, name: &str) -> Option<usize> {
    let mut brackets = 0usize;
    let mut parentheses = 0usize;
    for (offset, character) in Unquoted::new(selector) {
        match character {
            '[' => brackets += 1,
            ']' => brackets = brackets.saturating_sub(1),
            _ if brackets != 0 => {}
            '(' => parentheses += 1,
            ')' => parentheses = parentheses.saturating_sub(1),
            ':' if parentheses == 0 && starts_with_name(&selector[offset..], name) => {
                return Some(offset);
            }
            _ => {}
        }
    }
    None
}

fn has_unhandled_shadow_pseudo(selector: &str) -> bool {
    let mut attribute_depth = 0usize;
    for (offset, character) in Unquoted::new(selector) {
        match character {
            '[' => attribute_depth += 1,
            ']' => attribute_depth = attribute_depth.saturating_sub(1),
            ':' if attribute_depth == 0 => {
                let tail = &selector[offset..];
                if starts_with_name(tail, HOST) || starts_with_name(tail, SLOTTED) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn host_selector<'a>(
    condition: &'a str,
    remainder: &'a str,
    root: NodeId,
) -> Option<ScopedSelector<'a>> {
    if remainder.is_empty() {
        let scope = RuleScope::Host(root);
        return Some(ScopedSelector::new(condition, scope, None));
    }
    let separated = remainder.len() != remainder.trim_start().len();
    let remainder = remainder.trim_start();
    if let Some(target) = remainder.strip_prefix('>') {
        let target = target.trim_start();
        let scope = RuleScope::HostChild(root);
        return (!target.is_empty()).then(|| ScopedSelector::new(target, scope, Some(condition)));
    }
    if !separated || remainder.is_empty() || remainder.starts_with(['+', '~']) {
        return None;
    }
    let scope = RuleScope::Shadow(root);
    Some(ScopedSelector::new(remainder, scope, Some(condition)))
}
