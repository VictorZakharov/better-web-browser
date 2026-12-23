//! Styles remembered with the inputs they were cascaded from.
//!
//! A change high in the document, such as a class written to `body`, invalidates every descendant,
//! though few of them then match other rules. Matching selectors is cheap next to applying the
//! declarations, whose values are parsed for each element. An element whose matched rules, own
//! attributes and parent style are the ones its last style came from therefore keeps that style.
//! Debug builds cascade every such element again and assert equality.
use super::*;

/// Remembered elements outlive their eviction from `StyleSet::styles`; this bounds them.
const MAX_REMEMBERED: usize = 32_768;

struct Remembered {
    /// Covers the element's attributes and its place in the tree.
    version: u64,
    /// Kept alive, so that no other style can have its address.
    parent: Arc<ComputedStyle>,
    /// Addresses in the compiled rules that `Inputs` keeps alive.
    rules: Box<[*const Rule]>,
    style: Arc<ComputedStyle>,
}

/// What every style of a set depends on.
#[derive(Clone)]
struct Inputs {
    compiled: std::rc::Rc<sheets::CompiledRules>,
    document_base_url: String,
    viewport_width: f32,
    viewport_height: f32,
    resolution_dppx: f32,
}

#[derive(Default)]
pub(super) struct RememberedStyles {
    inputs: Option<Inputs>,
    elements: NodeMap<NodeId, Remembered>,
    #[cfg(test)]
    pub(super) reused: usize,
}

impl std::fmt::Debug for RememberedStyles {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "RememberedStyles({})", self.elements.len())
    }
}

impl RememberedStyles {
    pub(super) fn forget(&mut self, node: NodeId) {
        self.elements.remove(&node);
    }
}

impl StyleSet {
    pub(super) fn compute_style(
        &self,
        node: &NodeRef,
        parent: Option<&Arc<ComputedStyle>>,
    ) -> Arc<ComputedStyle> {
        let cascade = || self.cascade_style(node, parent.map(Arc::as_ref));
        let Some(parent) = parent.filter(|_| self.is_rememberable(node)) else {
            return Arc::new(cascade());
        };
        let matching = self.matching_rules(node, None);
        // Shadow and `@scope` rules also depend on where their roots are.
        if matching.iter().any(|rule| {
            !matches!(rule.scope, RuleScope::Document)
                || !rule.css_scopes.is_empty()
                || rule.part.is_some()
        }) {
            return Arc::new(cascade());
        }
        let version = node.own_mutation_version();
        let mut remembered = self.remembered.borrow_mut();
        self.sync_remembered_inputs(&mut remembered);
        if let Some(entry) = remembered.elements.get(&node.id())
            && entry.version == version
            && Arc::ptr_eq(&entry.parent, parent)
            && entry.rules.len() == matching.len()
            && std::iter::zip(&entry.rules, &matching)
                .all(|(&before, &now)| std::ptr::eq(before, now))
        {
            let style = Arc::clone(&entry.style);
            #[cfg(debug_assertions)]
            assert_eq!(
                *style,
                cascade(),
                "remembered style differs from a full cascade for {:?}",
                node.tag_name()
            );
            #[cfg(test)]
            {
                remembered.reused += 1;
            }
            return style;
        }
        let mut style = Arc::new(self.cascade_matching(node, Some(&**parent), &matching));
        // The same allocation for an equal style lets the element's children keep theirs.
        if let Some(entry) = remembered.elements.get(&node.id())
            && entry.style == style
        {
            style = Arc::clone(&entry.style);
        }
        if remembered.elements.len() >= MAX_REMEMBERED {
            remembered.elements.clear();
        }
        remembered.elements.insert(
            node.id(),
            Remembered {
                version,
                parent: Arc::clone(parent),
                rules: matching.into_iter().map(std::ptr::from_ref).collect(),
                style: Arc::clone(&style),
            },
        );
        style
    }

    fn sync_remembered_inputs(&self, remembered: &mut RememberedStyles) {
        let current = remembered.inputs.as_ref().is_some_and(|inputs| {
            std::rc::Rc::ptr_eq(&inputs.compiled, &self.compiled)
                && inputs.document_base_url == self.document_base_url
                && inputs.viewport_width == self.viewport_width
                && inputs.viewport_height == self.viewport_height
                && inputs.resolution_dppx == self.resolution_dppx
        });
        if !current {
            remembered.elements.clear();
            remembered.inputs = Some(Inputs {
                compiled: std::rc::Rc::clone(&self.compiled),
                document_base_url: self.document_base_url.clone(),
                viewport_width: self.viewport_width,
                viewport_height: self.viewport_height,
                resolution_dppx: self.resolution_dppx,
            });
        }
    }

    /// Whether `node`'s style depends, besides its parent style and matched rules, only on its
    /// own attributes: not on native state, effects, or how its parent presents it.
    fn is_rememberable(&self, node: &NodeRef) -> bool {
        let Some(element) = node.element() else {
            return false;
        };
        if element.shadow_root.borrow().is_some()
            || element.animation_style.borrow().is_some()
            || element.transition_style.borrow().is_some()
            || element.fullscreen.get()
            || element.popover_order.get() != 0
            // Automatic direction reads the text inside the element.
            || element.name.local.as_ref() == "bdi"
            || element.attrs.borrow().iter().any(|attribute| {
                attribute.name.local.as_ref() == "dir"
                    && attribute.value.trim().eq_ignore_ascii_case("auto")
            })
        {
            return false;
        }
        let Some(parent) = node.parent() else {
            return false;
        };
        matches!(parent.data, NodeData::Element(_))
            // Its children are hidden by the position of its summary.
            && parent.tag_name() != Some("details")
            && parent.shadow_root().is_none()
            && matches!(Node::tree_root(node).data, NodeData::Document)
            && !(self.visited_link_colors
                && crate::engine::css::selector_match::visited::is_visited_link(
                    node,
                    &self.document_base_url,
                ))
    }
}

#[cfg(test)]
mod tests;
