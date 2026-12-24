//! Elements by tag name, remembered while no element of any tree moves.
//!
//! Layout, the document title and script queries ask for a few names on every frame, and
//! most frames change text, attributes and styles but not which elements there are.
use super::{Node, NodeId, NodeRef};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

/// More names than this are forgotten rather than kept: pages choose them.
const MAX_LISTS: usize = 256;

thread_local! {
    static ELEMENT_LINKS: Cell<u64> = const { Cell::new(0) };
    static LISTS: RefCell<Lists> = RefCell::default();
}

#[derive(Default)]
struct Lists {
    links: u64,
    named: HashMap<NodeId, HashMap<Box<str>, Named>>,
    count: usize,
    embeds: Option<(NodeId, bool)>,
}

impl Lists {
    /// These lists, emptied first when an element moved since they were made.
    fn current(&mut self) -> &mut Self {
        let links = ELEMENT_LINKS.get();
        if self.links != links || self.count >= MAX_LISTS {
            *self = Self {
                links,
                ..Self::default()
            };
        }
        self
    }
}

enum Named {
    /// Asked for once. A tree that changes before the next question is not worth a list.
    Asked,
    Known(Rc<[Weak<Node>]>),
}

/// An element was given a parent, taken from one, or gained a shadow root.
pub(in crate::engine::dom) fn count_element_link() {
    ELEMENT_LINKS.set(ELEMENT_LINKS.get().wrapping_add(1));
}

/// Equal while no element was given a parent, taken from one, or gained a shadow root.
pub(super) fn element_links() -> u64 {
    ELEMENT_LINKS.get()
}

impl Node {
    /// `root` and its descendants of this tag name, in tree order.
    pub(crate) fn elements_named<'a>(
        root: &NodeRef,
        name: &'a str,
    ) -> impl Iterator<Item = NodeRef> + use<'a> {
        let known = Self::known_elements_named(root, name, true);
        let walk = known
            .is_none()
            .then(|| Self::descendants(root).filter(move |node| node.tag_name() == Some(name)));
        let known = known
            .into_iter()
            .flat_map(|list| (0..list.len()).filter_map(move |index| list[index].upgrade()));
        known.chain(walk.into_iter().flatten())
    }

    /// The same elements where a list of them exists, or is due because this is the second
    /// question about an unchanged tree. `None` asks the caller to walk.
    pub(crate) fn known_elements_named(
        root: &NodeRef,
        name: &str,
        build: bool,
    ) -> Option<Rc<[Weak<Node>]>> {
        LISTS.with_borrow_mut(|lists| {
            let lists = lists.current();
            let named = lists.named.entry(root.id()).or_default();
            match named.get(name) {
                Some(Named::Known(list)) => Some(Rc::clone(list)),
                Some(Named::Asked) if build => {
                    let list: Rc<[_]> = Self::descendants(root)
                        .filter(|node| node.tag_name() == Some(name))
                        .map(|node| Rc::downgrade(&node))
                        .collect();
                    named.insert(name.into(), Named::Known(Rc::clone(&list)));
                    Some(list)
                }
                Some(Named::Asked) => None,
                None => {
                    named.insert(name.into(), Named::Asked);
                    lists.count += 1;
                    None
                }
            }
        })
    }

    /// Whether the document or a shadow tree of it holds a frame, video or audio element.
    pub(crate) fn has_embedded_players(document: &NodeRef) -> bool {
        LISTS.with_borrow_mut(|lists| {
            let lists = lists.current();
            if let Some((_, known)) = lists.embeds.filter(|(id, _)| *id == document.id()) {
                return known;
            }
            let found = Self::shadow_including_descendants(document)
                .any(|node| matches!(node.tag_name(), Some("iframe" | "video" | "audio")));
            lists.embeds = Some((document.id(), found));
            found
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::dom::{ShadowRootMode, parse};

    fn ids(root: &NodeRef, name: &str) -> Vec<NodeId> {
        let walked: Vec<_> = Node::descendants(root)
            .filter(|node| node.tag_name() == Some(name))
            .map(|node| node.id())
            .collect();
        // The first answer walks, the second makes the list and the third reads it.
        for _ in 0..3 {
            let named: Vec<_> = Node::elements_named(root, name)
                .map(|node| node.id())
                .collect();
            assert_eq!(named, walked);
        }
        walked
    }

    #[test]
    fn a_list_follows_every_change_to_the_tree() {
        let dom = parse("<main><p id=a></p><section><p id=b></p></section></main>");
        let document = &dom.document;
        let main = dom.elements_named("main").next().unwrap();
        assert_eq!(ids(document, "p").len(), 2);
        assert_eq!(ids(&main, "main"), [main.id()], "the root itself counts");

        let first = dom.elements_named("p").next().unwrap();
        assert!(Node::remove_child(&main, &first));
        assert_eq!(ids(document, "p").len(), 1);
        Node::append_child(&main, first.clone());
        assert_eq!(
            ids(document, "p").last(),
            Some(&first.id()),
            "order follows"
        );

        let holder = Node::create_element_for(document, "div");
        Node::append_child(&holder, Node::create_element_for(document, "p"));
        assert_eq!(
            ids(document, "p").len(),
            2,
            "a detached tree is not in the document"
        );
        Node::append_child(&main, holder.clone());
        assert_eq!(ids(document, "p").len(), 3);
        for child in Node::parse_html_fragment(&holder, "<p></p><p></p>", false) {
            Node::append_child(&holder, child);
        }
        assert_eq!(ids(document, "p").len(), 5);
        Node::set_text_content(&holder, "");
        assert_eq!(ids(document, "p").len(), 2);
    }

    #[test]
    fn text_and_attribute_changes_keep_the_list() {
        let dom = parse("<main><p>one</p></main>");
        let paragraph = dom.elements_named("p").next().unwrap();
        ids(&dom.document, "p");
        paragraph.set_attr("class", "x");
        Node::set_text_content(&paragraph, "two");
        assert!(Node::known_elements_named(&dom.document, "p", false).is_some());
    }

    #[test]
    fn a_player_is_found_when_it_arrives_in_a_shadow_tree() {
        let dom = parse("<main></main>");
        let main = dom.elements_named("main").next().unwrap();
        assert!(!Node::has_embedded_players(&dom.document));
        let shadow = Node::attach_shadow(&main, ShadowRootMode::Open, false, false, false).unwrap();
        assert!(!Node::has_embedded_players(&dom.document));
        Node::append_child(&shadow, Node::create_element_for(&dom.document, "video"));
        assert!(Node::has_embedded_players(&dom.document));
        Node::set_text_content(&shadow, "");
        assert!(!Node::has_embedded_players(&dom.document));
    }
}
