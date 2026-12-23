//! Which changes can alter what a document names: its images, style sheets, links, drawings and
//! base URL.
//!
//! Finding those walks the whole document. Pages change text, classes and inline styles far more
//! often, on many pages in every frame, and none of that names a resource.
use super::{Node, NodeData, NodeRef};

/// Elements whose attributes or text decide what is loaded or which style sheets apply.
const NAMING_ELEMENTS: &[&str] = &[
    "audio", "base", "embed", "iframe", "image", "img", "input", "link", "meta", "object",
    "picture", "script", "slot", "source", "style", "template", "track", "video",
];

impl Node {
    /// The document version of the last change that can have altered which resources the document
    /// names. Never newer than `document_mutation_version`.
    pub(crate) fn document_resource_version(&self) -> u64 {
        self.identity.resource_version.get()
    }

    /// Records a change that may name other resources.
    pub(in crate::engine::dom) fn mark_mutated(&self) {
        self.bump_versions(true);
    }

    /// Records a change to an attribute or the text of this node.
    pub(in crate::engine::dom) fn mark_content_mutated(&self) {
        let naming = match &self.data {
            NodeData::Element(_) => self.names_resources(),
            _ => self.parent().is_none_or(|parent| parent.names_resources()),
        };
        self.bump_versions(naming);
    }

    /// Records a change to state that only styles and scripts read.
    pub(in crate::engine::dom) fn mark_presentation_mutated(&self) {
        self.bump_versions(false);
    }

    /// Records that `child` was added to or removed from this node.
    pub(in crate::engine::dom) fn mark_child_mutated(&self, child: &NodeRef) {
        self.mark_children_mutated(child.is_character_data());
    }

    /// Records added or removed children, all of them character data when `only_text`.
    pub(in crate::engine::dom) fn mark_children_mutated(&self, only_text: bool) {
        self.bump_child_list_version();
        self.bump_versions(!only_text || self.names_resources());
    }

    pub(crate) fn is_character_data(&self) -> bool {
        matches!(
            self.data,
            NodeData::Text(_)
                | NodeData::Cdata(_)
                | NodeData::Comment(_)
                | NodeData::ProcessingInstruction { .. }
        )
    }

    fn names_resources(&self) -> bool {
        self.tag_name()
            .is_some_and(|name| NAMING_ELEMENTS.contains(&name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::dom::parse;

    #[test]
    fn only_changes_that_can_name_resources_advance_the_resource_version() {
        let dom = parse(
            "<style>p{}</style><p id=a>one</p><img src=a.png><picture><source srcset=b.png></picture>",
        );
        let find = |name: &str| dom.elements_named(name).next().unwrap();
        let paragraph = find("p");
        let advances = |change: &dyn Fn()| {
            let (all, resources) = (
                dom.document.document_mutation_version(),
                dom.document.document_resource_version(),
            );
            change();
            assert!(dom.document.document_mutation_version() > all);
            dom.document.document_resource_version() > resources
        };
        assert!(!advances(&|| Node::set_text_content(&paragraph, "two")));
        assert!(!advances(&|| {
            paragraph.set_attr("class", "x");
        }));
        assert!(!advances(&|| {
            paragraph.set_animation_style("opacity:0");
        }));
        let text = paragraph.children.borrow()[0].clone();
        assert!(!advances(&|| Node::set_text_content(&text, "three")));

        assert!(advances(&|| {
            find("img").set_attr("src", "c.png");
        }));
        assert!(advances(&|| {
            find("source").set_attr("srcset", "d.png");
        }));
        assert!(advances(&|| Node::set_text_content(&find("style"), "q{}")));
        let rules = find("style").children.borrow()[0].clone();
        assert!(advances(&|| Node::set_text_content(&rules, "i{}")));
        let image = find("img");
        assert!(advances(&|| {
            Node::append_child(&paragraph, image.clone());
        }));
        assert!(advances(&|| Node::set_text_content(&paragraph, "")));
    }
}
