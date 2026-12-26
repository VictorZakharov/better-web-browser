//! Structural pseudo-class matching against the DOM tree.
use super::*;

pub(super) fn compound_structural_matches(
    selector: &CompoundSelector,
    node: &NodeRef,
    scope: Option<NodeId>,
) -> bool {
    let positions = selector.pseudo_classes;
    if !positions.intersects(PseudoClasses::POSITIONAL) && selector.nth.is_empty() {
        return true;
    }
    let Some(parent) = node.parent() else {
        return false;
    };
    let children = parent.children.borrow();
    let siblings = Siblings {
        node,
        children: &children,
    };
    siblings.match_children(positions)
        && siblings.match_types(positions)
        && selector
            .nth
            .iter()
            .all(|nth| siblings.match_nth(nth, scope))
}

/// An element among its siblings. Counting in place keeps the checks free of per-element
/// sibling lists.
struct Siblings<'a> {
    node: &'a NodeRef,
    children: &'a [NodeRef],
}

impl Siblings<'_> {
    fn elements(&self) -> impl DoubleEndedIterator<Item = &NodeRef> {
        self.children
            .iter()
            .filter(|child| child.element().is_some())
    }

    fn is_node(&self, element: Option<&NodeRef>) -> bool {
        element.is_some_and(|element| element.id() == self.node.id())
    }

    /// An element is first (last) when no element sibling precedes (follows) it.
    fn match_children(&self, positions: PseudoClasses) -> bool {
        const FIRST: PseudoClasses =
            PseudoClasses::of(&[PseudoClass::FirstChild, PseudoClass::OnlyChild]);
        const LAST: PseudoClasses =
            PseudoClasses::of(&[PseudoClass::LastChild, PseudoClass::OnlyChild]);
        (!positions.intersects(FIRST) || self.is_node(self.elements().next()))
            && (!positions.intersects(LAST) || self.is_node(self.elements().next_back()))
    }

    fn match_types(&self, positions: PseudoClasses) -> bool {
        const FIRST: PseudoClasses =
            PseudoClasses::of(&[PseudoClass::FirstOfType, PseudoClass::OnlyOfType]);
        const LAST: PseudoClasses =
            PseudoClasses::of(&[PseudoClass::LastOfType, PseudoClass::OnlyOfType]);
        let (first, last) = (positions.intersects(FIRST), positions.intersects(LAST));
        if !first && !last {
            return true;
        }
        self.position(|child| self.same_type(child))
            .is_some_and(|(index, count)| (!first || index == 1) && (!last || index == count))
    }

    fn match_nth(&self, nth: &NthSelector, scope: Option<NodeId>) -> bool {
        let position = self.position(|child| {
            if nth.of_type {
                self.same_type(child)
            } else {
                nth.filter.is_empty()
                    || nth
                        .filter
                        .iter()
                        .any(|filter| selector_matches_with_scope(filter, child, scope))
            }
        });
        position.is_some_and(|(position, count)| {
            let one_based = if nth.from_end {
                count + 1 - position
            } else {
                position
            };
            matches_an_plus_b(one_based, nth.a, nth.b)
        })
    }

    fn same_type(&self, child: &NodeRef) -> bool {
        child.tag_name() == self.node.tag_name()
            && child.namespace_uri() == self.node.namespace_uri()
    }

    /// The 1-based position of the element among the siblings that pass `include`, and their
    /// count.
    fn position(&self, include: impl Fn(&NodeRef) -> bool) -> Option<(usize, usize)> {
        let (mut position, mut count) = (None, 0);
        for child in self.elements().filter(|child| include(child)) {
            count += 1;
            if self.is_node(Some(child)) {
                position = Some(count);
            }
        }
        position.map(|position| (position, count))
    }
}

/// Any element or non-empty text child, even white space only, defeats `:empty`. The
/// Selectors 4 draft's white-space allowance is implemented by no shipping engine, so this
/// follows the interoperable Selectors 3 definition.
/// https://www.w3.org/TR/selectors-3/#empty-pseudo
/// https://drafts.csswg.org/selectors-4/#the-empty-pseudo
pub(super) fn matches_empty(node: &NodeRef) -> bool {
    node.children
        .borrow()
        .iter()
        .all(|child| match &child.data {
            dom::NodeData::Element(_) => false,
            dom::NodeData::Text(text) | dom::NodeData::Cdata(text) => text.borrow().is_empty(),
            _ => true,
        })
}

fn matches_an_plus_b(index: usize, a: i32, b: i32) -> bool {
    let delta = index as i64 - i64::from(b);
    let a = i64::from(a);
    if a == 0 {
        delta == 0
    } else {
        delta % a == 0 && delta / a >= 0
    }
}
