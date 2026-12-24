//! Counts the changes to each document node of this thread.
//!
//! Script keeps what it read from a node until that node's count moves. It reads the counts
//! from memory, which takes far less than a native call to ask whether anything changed.
use super::{Node, NodeId, NodeRef};
use std::cell::Cell;
use std::rc::{Rc, Weak};

/// Nodes share a count when their identities meet here, which only costs script a second read.
const NODE_COUNTS: usize = 1 << 16;

thread_local! {
    // Never freed: array buffers of the script engine may outlive this thread's other values.
    static NODE_CHANGES: &'static [Cell<u32>] =
        Box::leak(vec![Cell::new(0); NODE_COUNTS].into_boxed_slice());
}

/// One count per `node_slot`. Each moves with every change to its nodes themselves: their
/// attributes, text, child list and parent, but not what happens further up or down the tree.
/// Only equality means anything: the counts wrap.
pub(crate) fn node_change_counts() -> &'static [Cell<u32>] {
    NODE_CHANGES.with(|changes| *changes)
}

/// The place of a node's count, which a node keeps for life.
pub(crate) fn node_slot(id: NodeId) -> u32 {
    let spread = id.document().wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
    (id.local().wrapping_add(spread) % NODE_COUNTS as u64) as u32
}

pub(super) fn count_change(id: NodeId) {
    let count = &node_change_counts()[node_slot(id) as usize];
    count.set(count.get().wrapping_add(1));
}

impl Node {
    /// Every link from a node to its parent is made and broken here, so that script notices.
    pub(in crate::engine::dom) fn set_parent(&self, parent: Option<&NodeRef>) {
        self.parent
            .set(parent.map(Rc::downgrade as fn(&NodeRef) -> Weak<Node>));
        count_change(self.id());
        if self.element().is_some() {
            super::named_elements::count_element_link();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::dom::parse;

    fn count(node: &NodeRef) -> u32 {
        node_change_counts()[node_slot(node.id()) as usize].get()
    }

    #[test]
    fn a_node_counts_its_own_changes_and_not_its_neighbours() {
        let dom = parse("<main><p id=a>one</p><p id=b>two</p></main>");
        let main = dom.elements_named("main").next().unwrap();
        let [first, second]: [NodeRef; 2] = dom
            .elements_named("p")
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        let before = [&main, &first, &second].map(count);
        first.set_attr("class", "x");
        assert_ne!(count(&first), before[1]);
        assert_eq!([count(&main), count(&second)], [before[0], before[2]]);

        let before = [&main, &first, &second].map(count);
        assert!(Node::remove_child(&main, &first));
        assert_ne!(count(&main), before[0], "the child list changed");
        assert_ne!(count(&first), before[1], "the parent changed");
        assert_eq!(count(&second), before[2]);

        let before = [&main, &first].map(count);
        assert!(Node::insert_before(&main, first.clone(), &second));
        assert_ne!([&main, &first].map(count), before);
    }
}
