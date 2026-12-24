//! Elements by id, remembered while no element of any tree moves and no id changes.
//!
//! A lookup that finds nothing walks the whole tree, and pages repeat such lookups: whether
//! a screen that left is still there, for one.
use super::named_elements::element_links;
use super::{Node, NodeId, NodeRef};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

/// Trees remembered at once: a document and the shadow trees it asks.
const MAX_TREES: usize = 64;

thread_local! {
    static ID_CHANGES: Cell<u64> = const { Cell::new(0) };
    static TREES: RefCell<Trees> = RefCell::default();
}

#[derive(Default)]
struct Trees {
    counted: (u64, u64),
    known: HashMap<NodeId, Identified>,
}

enum Identified {
    /// Asked once. A tree that changes before the next question is not worth a list.
    Asked,
    Known(HashMap<Box<str>, Weak<Node>>),
}

/// An element gained, lost or changed its id.
pub(super) fn count_id_change() {
    ID_CHANGES.set(ID_CHANGES.get().wrapping_add(1));
}

impl Node {
    /// The first descendant of `root` in tree order with this id.
    pub(crate) fn descendant_with_id(root: &NodeRef, id: &str) -> Option<NodeRef> {
        TREES.with_borrow_mut(|trees| {
            let counted = (element_links(), ID_CHANGES.get());
            if trees.counted != counted || trees.known.len() >= MAX_TREES {
                *trees = Trees {
                    counted,
                    ..Trees::default()
                };
            }
            match trees.known.get_mut(&root.id()) {
                Some(Identified::Known(list)) => list.get(id).and_then(Weak::upgrade),
                Some(asked) => {
                    let mut list = HashMap::new();
                    Self::find_descendant(root, &mut |node| {
                        if let Some(id) = node.attr_ref("id") {
                            list.entry(Box::from(&*id))
                                .or_insert_with(|| Rc::downgrade(node));
                        }
                        false
                    });
                    let found = list.get(id).and_then(Weak::upgrade);
                    *asked = Identified::Known(list);
                    found
                }
                None => {
                    trees.known.insert(root.id(), Identified::Asked);
                    Self::find_descendant(root, &mut |node| {
                        node.attr_ref("id").is_some_and(|given| *given == *id)
                    })
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::dom::parse;

    /// The first answer walks, the second makes the list and the third reads it.
    fn tag_with(root: &NodeRef, id: &str) -> Option<String> {
        let [walked, listed, read] = [(); 3].map(|()| {
            Node::descendant_with_id(root, id).map(|node| node.tag_name().unwrap().to_owned())
        });
        assert_eq!(walked, listed);
        assert_eq!(walked, read);
        walked
    }

    #[test]
    fn ids_follow_every_change_to_the_tree_and_its_attributes() {
        let dom = parse("<main id=m><p id=a></p><i id=a></i><b></b></main>");
        let document = &dom.document;
        let [main, paragraph, bold] =
            ["main", "p", "b"].map(|name| dom.elements_named(name).next().unwrap());
        assert_eq!(tag_with(document, "a").as_deref(), Some("p"), "the first");
        assert_eq!(tag_with(document, "b"), None);
        assert_eq!(tag_with(&main, "m"), None, "the root is not its descendant");

        assert!(Node::remove_child(&main, &paragraph));
        assert_eq!(tag_with(document, "a").as_deref(), Some("i"));
        Node::append_child(&main, paragraph.clone());
        assert_eq!(tag_with(document, "a").as_deref(), Some("i"), "last now");

        bold.set_attr("id", "b");
        assert_eq!(tag_with(document, "b").as_deref(), Some("b"));
        bold.set_attr_qualified("id", "c");
        assert_eq!(tag_with(document, "b"), None);
        assert_eq!(tag_with(document, "c").as_deref(), Some("b"));
        bold.set_attr_ns(None, None, "id", "d");
        assert_eq!(tag_with(document, "d").as_deref(), Some("b"));
        bold.remove_attr("id");
        assert_eq!(tag_with(document, "d"), None);
    }

    #[test]
    fn other_attributes_keep_the_list() {
        let dom = parse("<main id=m></main>");
        let main = dom.elements_named("main").next().unwrap();
        let before = ID_CHANGES.get();
        main.set_attr("class", "x");
        main.set_attr("style", "--x: 1");
        main.set_attr("id", "m");
        assert_eq!(ID_CHANGES.get(), before);
        main.set_attr("id", "n");
        assert_ne!(ID_CHANGES.get(), before);
    }
}
