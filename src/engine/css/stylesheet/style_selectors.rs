//! Selector-list parsing for ordinary, nested, scoped, and shadow-tree style rules.

use super::part_selectors::parse_part_selector;
use super::scope::parse_if_present;
use super::*;
use crate::engine::css::selector_parser::parse_style_rule_selector_with_parent;

#[derive(Clone)]
pub(super) struct StyleSelector {
    pub(super) selector: Selector,
    pub(super) pseudo: Option<PseudoElement>,
    pub(super) host_condition: Option<Selector>,
    pub(super) host_context: bool,
    pub(super) slotted_origin: Option<Selector>,
    pub(super) slotted_host_child: bool,
    pub(super) part: Option<PartSelector>,
    pub(super) scope: RuleScope,
}

impl StyleSelector {
    /// A selector without a host, slot or part.
    pub(super) fn new(selector: Selector, pseudo: Option<PseudoElement>, scope: RuleScope) -> Self {
        Self {
            selector,
            pseudo,
            host_condition: None,
            host_context: false,
            slotted_origin: None,
            slotted_host_child: false,
            part: None,
            scope,
        }
    }
}

pub(super) fn parse_style_selectors(
    prelude: &str,
    parent: Option<&[StyleSelector]>,
    scope: RuleScope,
    is_css_scoped: bool,
) -> Option<Vec<StyleSelector>> {
    let parent = parent.map(Parent::new);
    let mut selectors = Vec::new();
    for member in split_css_top_level(prelude, ',') {
        let member = crate::engine::css::selector_parser::trim_selector(member);
        if member.is_empty() {
            return None;
        }
        selectors.push(match &parent {
            Some(parent) => parent.nested_selector(member, scope)?,
            None => match parse_part_selector(member)? {
                Some(part) => part_selector(part, scope, is_css_scoped)?,
                None => top_level_selector(member, scope, is_css_scoped)?,
            },
        });
    }
    (!selectors.is_empty()).then_some(selectors)
}

/// The selectors that `&` stands for in a nested rule.
struct Parent {
    selectors: Vec<Selector>,
    specificity: Option<Specificity>,
    /// Nested host/slotted rules need a composed-tree selector model.
    /// Do not let unsupported nested rules escape their shadow root.
    crosses_trees: bool,
}

impl Parent {
    fn new(parents: &[StyleSelector]) -> Self {
        Self {
            selectors: parents
                .iter()
                .filter(|parent| parent.pseudo.is_none() && parent.part.is_none())
                .map(|parent| parent.selector.clone())
                .collect(),
            specificity: parents
                .iter()
                .map(|parent| parent.selector.specificity)
                .max(),
            crosses_trees: parents.iter().any(|parent| {
                parent.part.is_some()
                    || matches!(
                        parent.scope,
                        RuleScope::Host(_) | RuleScope::HostChild(_) | RuleScope::Slotted(_)
                    )
            }),
        }
    }

    fn nested_selector(&self, member: &str, scope: RuleScope) -> Option<StyleSelector> {
        if self.crosses_trees {
            return None;
        }
        let (selector, pseudo) =
            parse_style_rule_selector_with_parent(member, Some(&self.selectors), self.specificity)?;
        Some(StyleSelector::new(selector, pseudo, scope))
    }
}

fn part_selector(
    part: PartSelector,
    scope: RuleScope,
    is_css_scoped: bool,
) -> Option<StyleSelector> {
    // @scope matching currently uses the target element's tree. A part
    // selector's originating host needs separate scope-proximity logic.
    if is_css_scoped {
        return None;
    }
    let mut selector = parse_selector("[part]")?;
    selector.specificity = part.origin.specificity;
    selector.specificity.tags = selector.specificity.tags.saturating_add(1);
    Some(StyleSelector {
        part: Some(part),
        ..StyleSelector::new(selector, None, scope)
    })
}

fn top_level_selector(
    member: &str,
    scope: RuleScope,
    is_css_scoped: bool,
) -> Option<StyleSelector> {
    let scoped = scoped_selector(member, scope)?;
    let scoped_source = is_css_scoped.then(|| scope::scoped_selector_source(scoped.source));
    let source = scoped_source.as_deref().unwrap_or(scoped.source);
    let host_condition = parse_if_present(scoped.host_condition, parse_selector)?;
    let slotted_origin = parse_if_present(scoped.slotted_origin, parse_selector)?;
    let (mut selector, pseudo) = parse_style_rule_selector(source)?;
    let host_is_compound = host_condition
        .as_ref()
        .is_none_or(|condition| condition.compounds.len() == 1);
    if !host_is_compound || !fits_scope(&selector, pseudo, scoped.scope) {
        return None;
    }
    let specificity = &mut selector.specificity;
    // CSS Shadow §3.2.3: :host and :host() each contribute the
    // specificity of a pseudo-class, in addition to :host()'s argument.
    if matches!(scoped.scope, RuleScope::Host(_)) || host_condition.is_some() {
        specificity.classes = specificity.classes.saturating_add(1);
    }
    if let Some(condition) = &host_condition {
        add_specificity(specificity, condition.specificity);
    }
    if let Some(origin) = &slotted_origin {
        // ::slotted() has pseudo-element specificity plus its compound
        // argument; the originating slot selector also contributes.
        add_specificity(specificity, origin.specificity);
        specificity.tags = specificity.tags.saturating_add(1);
    }
    Some(StyleSelector {
        selector,
        pseudo,
        host_condition,
        host_context: scoped.host_context,
        slotted_origin,
        slotted_host_child: scoped.slotted_host_child,
        part: None,
        scope: scoped.scope,
    })
}

/// Hosts and slotted elements are matched by one compound selector.
fn fits_scope(selector: &Selector, pseudo: Option<PseudoElement>, scope: RuleScope) -> bool {
    let is_compound = selector.compounds.len() == 1;
    match scope {
        // CSS Shadow §3.2.4 requires a compound selector argument.
        RuleScope::Slotted(_) => is_compound && pseudo.is_none(),
        RuleScope::Host(_) => is_compound,
        _ => true,
    }
}

fn add_specificity(target: &mut Specificity, other: Specificity) {
    target.ids = target.ids.saturating_add(other.ids);
    target.classes = target.classes.saturating_add(other.classes);
    target.tags = target.tags.saturating_add(other.tags);
}
