//! Which rules let elements share styles, and which ids any selector names.
use super::super::*;
use super::state::StateFacts;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RuleSharing {
    /// The result follows from inputs the cache compares: the element's and its ancestors'
    /// names, classes, ids and compared attribute values.
    KeyDetermined,
    /// Evaluate on both elements; equal results keep the matched rule lists equal.
    Revalidate,
    /// The subject also reads its own position among its siblings or its hover and focus
    /// state, nothing else the cache leaves open: elements with equal [`StateFacts`] agree.
    SubjectState(StateFacts),
    /// Scoped, shadow and part rules order or apply by inputs the cache does not compare.
    Unshareable,
}

pub(super) fn referenced_ids(rules: &[Rule]) -> HashSet<String> {
    let mut ids = HashSet::new();
    for rule in rules {
        let scopes = rule
            .css_scopes
            .iter()
            .flat_map(|scope| scope.start.iter().chain(scope.end.iter()).flatten());
        let selectors = std::iter::once(&rule.selector)
            .chain(rule.host_condition.iter())
            .chain(rule.slotted_origin.iter())
            .chain(scopes);
        for selector in selectors {
            collect_ids(selector, &mut ids);
        }
    }
    ids
}

fn collect_ids(selector: &Selector, ids: &mut HashSet<String>) {
    for compound in selector.compounds.iter() {
        ids.extend(compound.id.iter().map(|id| id.to_ascii_lowercase()));
        let nested = compound
            .functional
            .iter()
            .flat_map(|functional| functional.selectors.iter())
            .chain(
                compound
                    .has
                    .iter()
                    .flatten()
                    .map(|relative| &relative.selector),
            )
            .chain(compound.nth.iter().flat_map(|nth| nth.filter.iter()));
        for selector in nested {
            collect_ids(selector, ids);
        }
    }
}

/// Whether `rule`'s subject compound names a tag or class `node` lacks. Elements whose local
/// inputs are equal have the same tag and classes, so such a rule matches neither of them and
/// needs no revalidation, whatever else its selector reads.
pub(super) fn subject_excludes(rule: &Rule, node: &NodeRef) -> bool {
    rule.selector.compounds.last().is_some_and(|subject| {
        subject.never_matches
            || subject
                .tag
                .as_deref()
                .is_some_and(|tag| node.tag_name() != Some(tag))
            || subject.classes.iter().any(|class| !node.has_class(class))
    })
}

pub(super) fn classify_rules(rules: &[Rule]) -> Vec<RuleSharing> {
    rules.iter().map(classify_rule).collect()
}

fn classify_rule(rule: &Rule) -> RuleSharing {
    if rule.part.is_some()
        || rule.host_condition.is_some()
        || rule.slotted_origin.is_some()
        || !rule.css_scopes.is_empty()
        || !matches!(rule.scope, RuleScope::Document)
    {
        return RuleSharing::Unshareable;
    }
    let ancestral = rule
        .selector
        .combinators
        .iter()
        .all(|combinator| matches!(combinator, Combinator::Descendant | Combinator::Child));
    let Some((subject, ancestors)) = rule.selector.compounds.split_last() else {
        return RuleSharing::Revalidate;
    };
    let mut state = StateFacts::default();
    if !ancestral || !ancestors.iter().all(key_determined) || !reads_only(subject, Some(&mut state))
    {
        RuleSharing::Revalidate
    } else if state == StateFacts::default() {
        RuleSharing::KeyDetermined
    } else {
        RuleSharing::SubjectState(state)
    }
}

fn key_determined(compound: &CompoundSelector) -> bool {
    reads_only(compound, None)
}

/// Whether `compound` reads only inputs the cache compares, plus, when `state` is given, the
/// element's own [`StateFacts`], which are recorded there. Exhaustive so that a new selector
/// feature is classified before it compiles.
fn reads_only(compound: &CompoundSelector, mut state: Option<&mut StateFacts>) -> bool {
    let CompoundSelector {
        tag: _,
        id: _,
        classes: _,
        never_matches: _,
        attributes,
        functional,
        has,
        nth,
        languages: _,
        directions,
        pseudo_classes,
    } = compound;
    for class in pseudo_classes.iter() {
        match class_input(class) {
            ClassInput::Compared => {}
            ClassInput::State(facts) => match state.as_deref_mut() {
                Some(state) => state.insert(facts),
                None => return false,
            },
            ClassInput::Other => return false,
        }
    }
    // Paired elements and ancestors have equal names, attribute lists and values except
    // for selector-only attributes, so presence tests and tests of compared values agree.
    // `:lang()` reads compared `lang` values up the paired ancestor chains.
    attributes.iter().all(|attribute| {
        matches!(attribute.operator, AttributeOperator::Exists)
            || !super::inputs::selector_only_attribute(&attribute.name.to_ascii_lowercase())
    }) && functional.iter().all(|functional| {
        // A selector list on the same element, without combinators, is decided by the
        // same inputs; `:not()` only negates that result.
        functional.selectors.iter().all(|selector| {
            selector.combinators.is_empty()
                && selector
                    .compounds
                    .iter()
                    .all(|compound| reads_only(compound, state.as_deref_mut()))
        })
    }) && has.is_empty()
        && nth.is_empty()
        && directions.is_empty()
}

/// What a pseudo-class reads about an element.
enum ClassInput {
    /// Only inputs the cache compares.
    Compared,
    State(StateFacts),
    Other,
}

// Flat match: one arm per pseudo-class, exhaustive for the same reason as `reads_only`.
fn class_input(class: PseudoClass) -> ClassInput {
    use PseudoClass::*;
    match class {
        // Outside the visited-link pass, which styles one link without sharing, every link
        // matches as unvisited, so link pseudo-classes read only the compared tag and `href`
        // presence. The root element never shares.
        AnyLink | Unvisited | Visited | Root => ClassInput::Compared,
        FirstChild => ClassInput::State(StateFacts::FIRST_CHILD),
        LastChild => ClassInput::State(StateFacts::LAST_CHILD),
        OnlyChild => ClassInput::State(StateFacts::FIRST_CHILD | StateFacts::LAST_CHILD),
        FirstOfType => ClassInput::State(StateFacts::FIRST_OF_TYPE),
        LastOfType => ClassInput::State(StateFacts::LAST_OF_TYPE),
        OnlyOfType => ClassInput::State(StateFacts::FIRST_OF_TYPE | StateFacts::LAST_OF_TYPE),
        Hover => ClassInput::State(StateFacts::HOVER),
        Focus => ClassInput::State(StateFacts::FOCUS),
        Empty | HasSlotted | Scope | Enabled | Disabled | ReadWrite | ReadOnly | Fullscreen
        | PopoverOpen | FocusWithin | Checked | Indeterminate | Valid | PlaceholderShown
        | Invalid | Required | Optional | InRange | OutOfRange => ClassInput::Other,
    }
}
