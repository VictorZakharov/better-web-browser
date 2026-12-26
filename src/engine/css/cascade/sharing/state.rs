//! The subject state that structural and user-action pseudo-classes read.
//
// Universal structural rules such as `.content > :first-child` and `:focus` reach every
// element, so style sharing would revalidate each of them for every hit. When nothing else in
// a rule is left open, its result follows from these few facts about the subject alone, and
// comparing them once replaces evaluating every such rule.
use super::*;

/// Facts about an element's position among its element siblings and its hover and focus
/// state, or the subset of them a rule reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::engine::css::cascade) struct StateFacts(u8);

impl StateFacts {
    pub(super) const FIRST_CHILD: Self = Self(1);
    pub(super) const LAST_CHILD: Self = Self(1 << 1);
    pub(super) const FIRST_OF_TYPE: Self = Self(1 << 2);
    pub(super) const LAST_OF_TYPE: Self = Self(1 << 3);
    pub(super) const HOVER: Self = Self(1 << 4);
    pub(super) const FOCUS: Self = Self(1 << 5);
    const POSITION: u8 = 0b1111;

    pub(super) fn insert(&mut self, facts: Self) {
        self.0 |= facts.0;
    }

    pub(super) fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The facts in `read` that hold for `node`, matching `selector_match`'s structural and
    /// user-action pseudo-classes.
    pub(super) fn of(node: &NodeRef, read: Self) -> Self {
        let mut facts = Self(0);
        if read.0 & Self::POSITION != 0
            && let Some(parent) = node.parent()
        {
            facts = Self::of_position(node, &parent.children.borrow(), read);
        }
        facts.insert_if(read.reads(Self::HOVER) && node.is_hovered(), Self::HOVER);
        facts.insert_if(read.reads(Self::FOCUS) && node.is_focused(), Self::FOCUS);
        facts
    }

    fn of_position(node: &NodeRef, siblings: &[NodeRef], read: Self) -> Self {
        let elements = || siblings.iter().filter(|child| child.element().is_some());
        let same_type = |child: &&NodeRef| {
            child.tag_name() == node.tag_name() && child.namespace_uri() == node.namespace_uri()
        };
        let mut facts = Self(0);
        let mut check = |fact: Self, holder: &dyn Fn() -> Option<NodeId>| {
            facts.insert_if(read.reads(fact) && holder() == Some(node.id()), fact);
        };
        check(Self::FIRST_CHILD, &|| {
            elements().next().map(|child| child.id())
        });
        check(Self::LAST_CHILD, &|| {
            elements().next_back().map(|child| child.id())
        });
        check(Self::FIRST_OF_TYPE, &|| {
            elements().find(same_type).map(|child| child.id())
        });
        check(Self::LAST_OF_TYPE, &|| {
            elements().rfind(same_type).map(|child| child.id())
        });
        facts
    }

    fn reads(self, fact: Self) -> bool {
        self.0 & fact.0 != 0
    }

    fn insert_if(&mut self, holds: bool, fact: Self) {
        if holds {
            self.insert(fact);
        }
    }
}

impl std::ops::BitOr for StateFacts {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// The facts the given candidate rules read, and their values for `node`: another element
/// with equal facts gets the same result from each [`RuleSharing::SubjectState`] rule.
pub(super) fn subject_state(
    node: &NodeRef,
    rules: impl IntoIterator<Item = RuleSharing>,
) -> (StateFacts, StateFacts) {
    let mut read = StateFacts::default();
    for rule in rules {
        if let RuleSharing::SubjectState(facts) = rule {
            read.insert(facts);
        }
    }
    (read, StateFacts::of(node, read))
}
