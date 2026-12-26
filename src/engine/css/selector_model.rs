//! Internal selector representation and specificity ordering.

mod pseudo_class;
pub(super) use pseudo_class::{PseudoClass, PseudoClasses};
use std::cmp::Ordering;
use std::rc::Rc;

#[derive(Debug, Clone)]
pub(super) struct Selector {
    // Sharing the immutable selector graph keeps nested selector lists linear in nesting depth.
    pub(super) compounds: Rc<Vec<CompoundSelector>>,
    pub(super) combinators: Rc<Vec<Combinator>>,
    pub(super) specificity: Specificity,
    /// Ancestor keys the selector requires; see `AncestorFilter::required_keys`.
    pub(super) ancestor_keys: Option<Rc<super::selector_match::AncestorFilter>>,
}

/// Structural equality: `ancestor_keys` and `specificity` are derived from the compounds and
/// combinators.
impl PartialEq for Selector {
    fn eq(&self, other: &Self) -> bool {
        (Rc::ptr_eq(&self.compounds, &other.compounds) || self.compounds == other.compounds)
            && (Rc::ptr_eq(&self.combinators, &other.combinators)
                || self.combinators == other.combinators)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct CompoundSelector {
    pub(super) tag: Option<String>,
    pub(super) id: Option<String>,
    pub(super) classes: Vec<String>,
    pub(super) attributes: Vec<AttributeSelector>,
    pub(super) functional: Vec<FunctionalSelector>,
    pub(super) has: Vec<Vec<RelativeSelector>>,
    pub(super) nth: Vec<NthSelector>,
    pub(super) languages: Vec<Vec<String>>,
    pub(super) directions: Vec<TextDirection>,
    pub(super) pseudo_classes: PseudoClasses,
    pub(super) never_matches: bool,
}

impl CompoundSelector {
    pub(super) fn requires(&self, class: PseudoClass) -> bool {
        self.requires_any(PseudoClasses::of(&[class]))
    }

    pub(super) fn requires_any(&self, classes: PseudoClasses) -> bool {
        self.pseudo_classes.intersects(classes)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct AttributeSelector {
    pub(super) name: String,
    pub(super) operator: AttributeOperator,
    pub(super) value: String,
    pub(super) case_sensitivity: AttributeCaseSensitivity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AttributeCaseSensitivity {
    Default,
    AsciiInsensitive,
    Sensitive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TextDirection {
    Ltr,
    Rtl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AttributeOperator {
    Exists,
    Equals,
    Includes,
    DashMatch,
    Prefix,
    Suffix,
    Substring,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct FunctionalSelector {
    pub(super) kind: FunctionalSelectorKind,
    pub(super) selectors: Vec<Selector>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FunctionalSelectorKind {
    Is,
    Where,
    Not,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct RelativeSelector {
    pub(super) selector: Selector,
    pub(super) search: RelativeSearch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RelativeSearch {
    Descendants,
    Children,
    /// Later siblings and their descendants (`+ a b`, `~ a > b`).
    FollowingSiblings,
    /// Only the element sibling this many places after the anchor (`+ a`, `+ a + b`).
    SiblingAt(usize),
    /// Only later element siblings (`~ a`, `+ a ~ b`).
    LaterSiblings,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct NthSelector {
    pub(super) a: i32,
    pub(super) b: i32,
    pub(super) from_end: bool,
    pub(super) of_type: bool,
    pub(super) filter: Vec<Selector>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Combinator {
    Descendant,
    Child,
    AdjacentSibling,
    GeneralSibling,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Specificity {
    pub(super) ids: u16,
    pub(super) classes: u16,
    pub(super) tags: u16,
}

impl Ord for Specificity {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.ids, self.classes, self.tags).cmp(&(other.ids, other.classes, other.tags))
    }
}

impl PartialOrd for Specificity {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
