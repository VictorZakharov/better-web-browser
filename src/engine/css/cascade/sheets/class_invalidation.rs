//! Bounded restyle scopes for `class` attribute changes, and for attributes that only
//! selectors read (`invalidation::selector_only_attribute`).
//
// A class token can only change matching for the element that carries it, for its descendants
// through descendant/child combinators, or for later siblings through sibling combinators.
// Restyling the element's parent subtree covers all three, but for the root element that is the
// whole document. When every rule that mentions a changed token uses it in the subject compound
// or in an ancestor compound, the affected elements are the element itself plus descendants that
// can match the subjects of those ancestor-position rules. Those are restyled as element roots:
// recalculated alone, with their subtree following only when their own style changes.
// A keyless subject (`.a > :not(.b)`) reached only through child combinators is bounded by its
// depth below the element, so only the elements at that depth are restyled. One below another
// compound that has a key (`.a .b *`) is bounded by the subtrees of that compound's elements.
// A use followed by a sibling combinator restyles the element's later siblings or its own
// subtree (see `siblings`). `:has()` and nested complex selectors keep the parent-subtree scope.
// An attribute selector on `class` (`[class*=x]`) can match differently after any token change,
// so it counts as a use of every changed token at its position; inside a complex nested
// selector it keeps the parent-subtree scope for every change.
// An attribute name is indexed like a class token: `[data-state=open] h2` bounds a `data-state`
// change to the element and its `h2` descendants, and a name no selector mentions restyles the
// element alone, since only `attr()` and its own style can read it. Entering or leaving `:hover`
// is indexed the same way under `invalidation::HOVER_STATE`, and so is `hidden`, whose
// presentational `display: none` is part of the element's own style. These are the descendant
// invalidation sets of Blink's style invalidation.
// https://chromium.googlesource.com/chromium/src/+/HEAD/third_party/blink/renderer/core/css/style-invalidation.md
// https://drafts.csswg.org/selectors-4/#combinators
use super::subject_keys::{KeyIndex, SubjectKey, ascii_lowercase};
use super::*;
use crate::engine::css::cascade::InvalidationFallbacks;
use crate::engine::css::selector_model::{Combinator, CompoundSelector};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

mod features;
mod siblings;
#[cfg(test)]
mod tests;

use features::{
    Feature, guarded_use, nested_complex_class_attribute, nested_simple_features,
    simple_class_attribute, use_of,
};
use siblings::{SiblingPath, later_element_siblings};

/// Positions in which rules use one class token.
#[derive(Debug, Default)]
struct ClassUse {
    subject: bool,
    /// Subject keys of rules that use the token in an ancestor compound.
    descendant_subjects: Vec<SubjectKey>,
    /// Depths below the element of keyless subjects reached only through child combinators.
    keyless_child_depths: Vec<usize>,
    /// Keys of compounds between the token and a keyless subject, all of whose descendants the
    /// subject may match.
    subtree_scopes: Vec<SubjectKey>,
    /// Whether a rule follows the token with a sibling combinator (see `siblings`).
    siblings: bool,
    /// Subject keys of rules that reach the element's later siblings from the token.
    later_sibling_subjects: Vec<SubjectKey>,
    /// Whether one of those rules also moves down from a later sibling.
    later_sibling_descendants: bool,
    /// Why the token's effect is not bounded by the element and its descendants.
    parent_scope: Option<Fallback>,
}

/// Why a change keeps the parent-subtree scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fallback {
    Nested,
    Unbounded,
}

#[derive(Debug, Default)]
pub(super) struct ClassInvalidation {
    uses: HashMap<String, ClassUse>,
    /// Positions of attribute selectors other than `[class]` (and of `:hover`), by ASCII-lowercase
    /// name and then by the key of the compound that carries them.
    attribute_uses: HashMap<String, HashMap<SubjectKey, ClassUse>>,
    /// Positions of `[class]` attribute selectors, which apply to every token.
    any_token: ClassUse,
    /// Nested complex `[class]` selectors or scoped/cross-tree rules: no token can be bounded.
    unbounded: bool,
}

/// Roots for one class change: subtrees to recalculate fully and element roots to recalculate
/// with an early cutoff.
#[derive(Debug, Default)]
struct ClassChangeRoots {
    subtrees: Vec<NodeRef>,
    elements: Vec<NodeRef>,
    /// Whole subtrees restyled for keyless descendant subjects.
    keyless_subtrees: usize,
    /// Whether a sibling-combinator use widened the scope beyond the element.
    siblings: bool,
}

impl ClassInvalidation {
    pub(super) fn for_rules(rules: &[Rule], cross_tree_or_scoped: bool) -> Self {
        let mut index = Self {
            unbounded: cross_tree_or_scoped,
            ..Self::default()
        };
        for rule in rules {
            index.include(&rule.selector);
        }
        index
    }

    fn include(&mut self, selector: &Selector) {
        let last = selector.compounds.len().saturating_sub(1);
        let subjects = SubjectKey::all_of(&selector.compounds[last]);
        for (position, compound) in selector.compounds.iter().enumerate() {
            let place = UsePosition {
                selector,
                position,
                last,
                subjects: &subjects,
                siblings: SiblingPath::of(&selector.combinators[position..]),
            };
            let (tokens, nested_tokens) = features_of(compound, Feature::Class);
            for token in tokens {
                place.record(use_of(&mut self.uses, &ascii_lowercase(&token)));
            }
            for token in nested_tokens {
                let class_use = use_of(&mut self.uses, &ascii_lowercase(&token));
                class_use.parent_scope.get_or_insert(Fallback::Nested);
            }
            // An element that cannot match the compound's tag, ID and classes cannot change
            // whether it matches, whatever its attribute or `:hover` state.
            let guard = SubjectKey::of(compound);
            let (names, nested_names) = features_of(compound, Feature::Attribute);
            for name in names {
                place.record(guarded_use(&mut self.attribute_uses, &name, &guard));
            }
            for name in nested_names {
                let class_use =
                    guarded_use(&mut self.attribute_uses, &name, &SubjectKey::default());
                class_use.parent_scope.get_or_insert(Fallback::Nested);
            }
            if simple_class_attribute(compound) {
                place.record(&mut self.any_token);
            }
            self.unbounded |= nested_complex_class_attribute(compound);
        }
    }

    /// Returns why the change needs the existing parent-subtree scope instead, if it does.
    fn roots(
        &self,
        node: &NodeRef,
        tokens: &[String],
        attributes: &[String],
    ) -> Result<ClassChangeRoots, Fallback> {
        if self.unbounded {
            return Err(Fallback::Unbounded);
        }
        let token_uses = tokens
            .iter()
            .filter_map(|token| self.uses.get(&*ascii_lowercase(token)));
        let class_attribute = (!tokens.is_empty()).then_some(&self.any_token);
        // Guards read the element's classes, so a class change in the same batch skips them.
        let classes_changed = !tokens.is_empty();
        let attribute_uses = attributes
            .iter()
            .filter_map(|name| self.attribute_uses.get(name))
            .flatten()
            .filter(|(guard, _)| classes_changed || guard.may_match(node))
            .map(|(_, class_use)| class_use);
        let mut reach = Reach::default();
        for class_use in token_uses.chain(class_attribute).chain(attribute_uses) {
            reach.include(class_use)?;
        }
        Ok(reach.roots(node))
    }
}

/// Everything the uses of one element's changed tokens and attributes can restyle.
#[derive(Default)]
struct Reach<'a> {
    keys: HashSet<&'a SubjectKey>,
    depths: HashSet<usize>,
    scopes: HashSet<&'a SubjectKey>,
    later_keys: HashSet<&'a SubjectKey>,
    later_descendants: bool,
    siblings: bool,
}

impl<'a> Reach<'a> {
    fn include(&mut self, class_use: &'a ClassUse) -> Result<(), Fallback> {
        if let Some(fallback) = class_use.parent_scope {
            return Err(fallback);
        }
        self.siblings |= class_use.siblings;
        self.later_keys.extend(&class_use.later_sibling_subjects);
        self.later_descendants |= class_use.later_sibling_descendants;
        self.keys.extend(&class_use.descendant_subjects);
        self.depths.extend(&class_use.keyless_child_depths);
        self.scopes.extend(&class_use.subtree_scopes);
        Ok(())
    }

    fn roots(self, node: &NodeRef) -> ClassChangeRoots {
        // `attr(class)` and presentational state still read the element's own attribute.
        let mut roots = ClassChangeRoots {
            elements: vec![node.clone()],
            siblings: self.siblings,
            ..ClassChangeRoots::default()
        };
        if !self.later_keys.is_empty() {
            later_sibling_roots(node, self.later_keys, self.later_descendants, &mut roots);
        }
        if self.keys.iter().any(|key| key.matches_any()) {
            roots.subtrees.push(node.clone());
            roots.keyless_subtrees += 1;
            return roots;
        }
        if !self.scopes.is_empty() {
            let index = KeyIndex::new(self.scopes);
            let below = Node::descendants(node).skip(1);
            roots
                .subtrees
                .extend(below.filter(|descendant| index.may_match(descendant)));
        }
        roots.add_levels(node, &self.depths);
        if !self.keys.is_empty() {
            roots.add_descendants(node, &KeyIndex::new(self.keys));
        }
        roots
    }
}

impl ClassChangeRoots {
    /// Adds the elements at `depths` below `node`.
    fn add_levels(&mut self, node: &NodeRef, depths: &HashSet<usize>) {
        let mut level = vec![node.clone()];
        for depth in 1..=depths.iter().copied().max().unwrap_or(0) {
            level = level
                .iter()
                .flat_map(|parent| parent.children.borrow().clone())
                .filter(|child| child.element().is_some())
                .collect();
            if depths.contains(&depth) {
                self.elements.extend(level.iter().cloned());
            }
        }
    }

    /// Adds the elements below `node` that may match `index` and are not roots yet.
    fn add_descendants(&mut self, node: &NodeRef, index: &KeyIndex) {
        let present = self
            .elements
            .iter()
            .map(|element| element.id())
            .collect::<HashSet<_>>();
        self.elements
            .extend(Node::descendants(node).skip(1).filter(|descendant| {
                !present.contains(&descendant.id()) && index.may_match(descendant)
            }));
    }
}

/// Where one compound of a selector uses its tokens and attributes.
struct UsePosition<'a> {
    selector: &'a Selector,
    position: usize,
    last: usize,
    subjects: &'a [SubjectKey],
    siblings: Option<SiblingPath>,
}

impl UsePosition<'_> {
    fn record(&self, class_use: &mut ClassUse) {
        let subjects = self.subjects.iter().cloned();
        match self.siblings {
            Some(SiblingPath::Down) => class_use.descendant_subjects.extend(subjects),
            Some(SiblingPath::Later { descends }) => {
                class_use.later_sibling_subjects.extend(subjects);
                class_use.later_sibling_descendants |= descends;
            }
            None if self.position == self.last => class_use.subject = true,
            None => self.record_in_ancestor(class_use),
        }
        class_use.siblings |= self.siblings.is_some();
    }

    fn record_in_ancestor(&self, class_use: &mut ClassUse) {
        let selector = self.selector;
        if self.subjects.iter().any(SubjectKey::matches_any) {
            let children_only = selector.combinators[self.position..]
                .iter()
                .all(|combinator| matches!(combinator, Combinator::Child));
            if children_only {
                let depth = self.last - self.position;
                class_use.keyless_child_depths.push(depth);
                return;
            }
            let between = &selector.compounds[self.position + 1..self.last];
            if let Some(scope) = nearest_keyed(between) {
                class_use.subtree_scopes.extend(scope);
                return;
            }
        }
        class_use
            .descendant_subjects
            .extend(self.subjects.iter().cloned());
    }
}

/// The names `compound` uses for its own element, and those in complex nested selectors.
fn features_of(
    compound: &CompoundSelector,
    feature: Feature,
) -> (Vec<Cow<'_, str>>, Vec<Cow<'_, str>>) {
    let mut simple = feature.of(compound);
    let mut nested_complex = Vec::new();
    nested_simple_features(compound, feature, &mut simple, &mut nested_complex);
    (simple, nested_complex)
}

/// The keys of the last of `compounds` that has any.
fn nearest_keyed(compounds: &[CompoundSelector]) -> Option<Vec<SubjectKey>> {
    compounds
        .iter()
        .rev()
        .map(SubjectKey::all_of)
        .find(|keys| !keys.iter().any(SubjectKey::matches_any))
}

/// Adds the later siblings of `node` (and their descendants when `descendants`) that can match
/// one of `keys` as element roots; a keyless subject takes them all, as whole subtrees when the
/// rule also moves down.
fn later_sibling_roots(
    node: &NodeRef,
    keys: HashSet<&SubjectKey>,
    descendants: bool,
    roots: &mut ClassChangeRoots,
) {
    let keyless = keys.iter().any(|key| key.matches_any());
    let index = KeyIndex::new(keys);
    for sibling in later_element_siblings(node) {
        if keyless && descendants {
            roots.subtrees.push(sibling);
            continue;
        }
        if keyless || index.may_match(&sibling) {
            roots.elements.push(sibling.clone());
        }
        if descendants {
            roots.elements.extend(
                Node::descendants(&sibling)
                    .skip(1)
                    .filter(|descendant| index.may_match(descendant)),
            );
        }
    }
}

impl StyleSet {
    /// Converts class and attribute changes into subtree roots and early-cutoff element roots. A change that
    /// cannot be bounded keeps its parent subtree (or the document for the root element); the
    /// result counts those and the whole subtrees of keyless descendant subjects.
    pub(crate) fn resolve_attribute_changes(
        &self,
        dom: &Dom,
        changes: &[crate::engine::invalidation::AttributeChange],
        subtrees: &mut Vec<NodeRef>,
        elements: &mut Vec<NodeRef>,
    ) -> InvalidationFallbacks {
        let mut fallbacks = InvalidationFallbacks::default();
        let ids = changes.iter().map(|change| change.node).collect::<Vec<_>>();
        let nodes = dom.find_nodes(&ids);
        for change in changes {
            let Some(node) = nodes.get(&change.node).cloned() else {
                continue;
            };
            match self
                .compiled
                .class_invalidation
                .roots(&node, &change.tokens, &change.attributes)
            {
                Ok(roots) => {
                    fallbacks.keyless_descendant += roots.keyless_subtrees as u64;
                    fallbacks.sibling_combinator += u64::from(roots.siblings);
                    subtrees.extend(roots.subtrees);
                    elements.extend(roots.elements);
                }
                Err(fallback) => {
                    *match fallback {
                        Fallback::Nested => &mut fallbacks.nested_selector,
                        Fallback::Unbounded => &mut fallbacks.unbounded_rules,
                    } += 1;
                    subtrees.push(
                        node.shadow_including_parent()
                            .unwrap_or_else(|| dom.document.clone()),
                    );
                }
            }
        }
        fallbacks
    }
}
