//! Styles for nodes that moved into a rendered slot.
//
// A slot below `display: none` leaves its assigned nodes unstyled. Removing or renaming it, or
// changing a node's `slot` attribute, can assign those nodes to a rendered slot elsewhere in the
// shadow tree, or make a rendered slot show its fallback content. No restyled root contains them
// then: a node's place in the flat tree changed without a change near its own style.
// https://dom.spec.whatwg.org/#assign-slottables
use super::*;

impl StyleSet {
    /// Hosts of the shadow trees whose slot assignment a change at one of `roots` may affect.
    pub(crate) fn hosts_of_changes(roots: &[NodeRef]) -> Vec<NodeRef> {
        let mut seen = HashSet::new();
        roots
            .iter()
            .flat_map(|root| {
                [
                    Node::tree_root(root).shadow_host(),
                    Some(root.clone()),
                    root.parent(),
                ]
            })
            .flatten()
            .filter(|host| host.shadow_root().is_some() && seen.insert(host.id()))
            .collect()
    }

    /// Styles what the rendered slots of `hosts` show and no earlier restyle reached.
    pub(crate) fn style_newly_slotted(&mut self, hosts: &[NodeRef], stats: &mut StyleRefreshStats) {
        if !self.defer_nonrendered_descendants {
            return;
        }
        for host in hosts {
            let Some(shadow) = host.shadow_root() else {
                continue;
            };
            let mut unstyled = self.unstyled_children(host);
            for slot in Node::descendants(&shadow).filter(|node| node.tag_name() == Some("slot")) {
                // Assigned nodes suppress the fallback content.
                let fallback = self.unstyled_children(&slot);
                if !fallback.is_empty() && Node::assigned_nodes(&slot, false).is_empty() {
                    unstyled.extend(fallback);
                }
            }
            for node in unstyled {
                // An earlier subtree of this loop may have held it. An unassigned node has the
                // host as its parent, and is not rendered.
                let Some(slot) = Node::composed_parent(&node)
                    .filter(|parent| parent.tag_name() == Some("slot"))
                    .filter(|_| !self.styles.contains_key(&node.id()))
                    .filter(|_| !self.has_deferred_ancestor(&node))
                else {
                    continue;
                };
                if let Some(parent) = self.styles.get(&slot.id()).cloned() {
                    self.recompute_subtree(&node, Some(&parent), stats);
                }
            }
        }
        stats.total_styles = self.styles.len();
    }

    fn unstyled_children(&self, parent: &NodeRef) -> Vec<NodeRef> {
        let children = parent.children.borrow();
        children
            .iter()
            .filter(|child| !self.styles.contains_key(&child.id()))
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::engine::dom::{Node, NodeRef, ShadowRootMode};
    use crate::engine::invalidation::{MutationKind, RenderInvalidation};
    use crate::engine::page::Page;

    const SHADOW: &str = "<style>slot{color:green}</style>\
        <section style='display:none'><slot id=hidden></slot></section>\
        <div><slot id=shown name=other>fallback <b>text</b></slot></div>";

    fn find(root: &NodeRef, id: &str) -> NodeRef {
        Node::shadow_including_descendants(root)
            .find(|node| node.attr("id").as_deref() == Some(id))
            .unwrap()
    }

    /// Applies `change`, refreshes from the root it returns, and checks that every rendered
    /// node has the style a new document gives it.
    fn check(markup: &str, shadow: &str, change: impl FnOnce(&NodeRef) -> NodeRef) {
        let mut page = Page::parse(
            &format!("<div id=host>{markup}</div>"),
            "https://example.test/",
        );
        let document = page.dom.document.clone();
        let root = Node::attach_shadow(
            &find(&document, "host"),
            ShadowRootMode::Open,
            false,
            false,
            false,
        )
        .unwrap();
        Node::replace_inner_html(&root, shadow, true);
        page.refresh_resources(800.0);
        let changed = change(&document);
        page.refresh_resources_after_invalidation(
            800.0,
            &RenderInvalidation {
                impact: MutationKind::ChildList.impact(),
                mutation_count: 1,
                roots: vec![changed.id()],
                ..RenderInvalidation::default()
            },
        );
        let fresh = page.style(800.0);
        let shown = page.cached_style(800.0).unwrap();
        let mut compared = 0;
        for node in Node::composed_descendants(&document) {
            if let Some(expected) = fresh.style_if_computed(&node) {
                assert_eq!(shown.style_if_computed(&node), Some(expected));
                compared += 1;
            }
        }
        assert!(compared > 5);
    }

    #[test]
    fn nodes_of_a_removed_hidden_slot_are_styled_in_the_slot_that_shows_them() {
        check(
            "<p id=light>text <i>inside</i></p>",
            "<section style='display:none'><slot id=hidden></slot></section><slot></slot>",
            |document| {
                let slot = find(document, "hidden");
                let parent = slot.parent().unwrap();
                Node::remove_from_parent(&slot);
                parent
            },
        );
    }

    #[test]
    fn nodes_are_styled_when_a_name_assigns_them_to_a_rendered_slot() {
        let markup = "<p id=light>text <i>inside</i></p>";
        check(markup, SHADOW, |document| {
            let light = find(document, "light");
            light.set_attr("slot", "other");
            light
        });
        check(markup, SHADOW, |document| {
            find(document, "hidden").set_attr("name", "none");
            let shown = find(document, "shown");
            shown.remove_attr("name");
            shown
        });
    }

    #[test]
    fn fallback_content_is_styled_when_its_slot_loses_its_nodes() {
        check("<p id=light slot=other>text</p>", SHADOW, |document| {
            let light = find(document, "light");
            light.remove_attr("slot");
            light
        });
    }
}
