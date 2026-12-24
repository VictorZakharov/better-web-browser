//! Tree walks that only borrow what they pass.
use super::{Node, NodeRef};

impl Node {
    /// The first descendant of `root` in tree order that `wanted` accepts. `wanted` must not
    /// change the tree. The depth of every tree is bounded, and so is this recursion.
    pub(crate) fn find_descendant(
        root: &NodeRef,
        wanted: &mut impl FnMut(&NodeRef) -> bool,
    ) -> Option<NodeRef> {
        for child in root.children.borrow().iter() {
            if wanted(child) {
                return Some(child.clone());
            }
            if let Some(found) = Self::find_descendant(child, wanted) {
                return Some(found);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descendants_are_visited_once_in_tree_order_without_the_root() {
        let dom = crate::engine::dom::parse("<main><p><b></b></p><i></i></main>");
        let main = dom.elements_named("main").next().unwrap();
        let mut seen = Vec::new();
        let none = Node::find_descendant(&main, &mut |node| {
            seen.push(node.tag_name().unwrap().to_owned());
            false
        });
        assert!(none.is_none());
        assert_eq!(seen, ["p", "b", "i"]);
        let found = Node::find_descendant(&main, &mut |node| node.tag_name() == Some("b"));
        assert_eq!(found.unwrap().tag_name(), Some("b"));
    }
}
