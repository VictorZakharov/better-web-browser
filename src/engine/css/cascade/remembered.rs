//! Styles remembered with the inputs they were cascaded from.
//!
//! A change high in the document, such as a class written to `body`, invalidates every descendant,
//! though few of them then match other rules. Matching selectors is cheap next to applying the
//! declarations, whose values are parsed for each element. An element or generated box whose
//! matched rules, own attributes and parent style are the ones its last style came from therefore
//! keeps that style. A window resize only ends that for styles that used the viewport, a change
//! of inherited custom properties for styles that referred to one of them, and any other change
//! of the parent for styles that inherit it.
//! Debug builds cascade every such element again and assert equality.
use super::*;
use crate::engine::css::cascade::style_reads::{self, StyleReads};
use crate::engine::css::stylesheet::RuleData;
use std::rc::Rc;

/// Remembered elements outlive their eviction from `StyleSet::styles`; this bounds them.
const MAX_REMEMBERED: usize = 32_768;
/// Each entry keeps two styles alive until the traversal ends.
const MAX_COMPARED_PARENTS: usize = 1_024;

struct Remembered {
    /// Covers the element's attributes and its place in the tree.
    version: u64,
    /// Kept alive, so that no other style can have its address.
    parent: Arc<ComputedStyle>,
    /// In matching order, with their layer ranks. Kept alive for the same reason.
    rules: Box<[(Rc<RuleData>, u32)]>,
    reads: StyleReads,
    /// The viewport `style` was computed for, which matters if it was read.
    viewport: (f32, f32),
    style: Arc<ComputedStyle>,
}

impl Remembered {
    fn has_inputs(&self, version: u64, viewport: (f32, f32), matching: &[&Rule]) -> bool {
        self.version == version
            && (self.viewport == viewport || !self.reads.viewport)
            && self.rules.len() == matching.len()
            && std::iter::zip(&self.rules, matching).all(|((data, rank), now)| {
                Rc::as_ptr(data) == now.data_ptr() && *rank == now.layer_rank
            })
    }
}

/// Shadow and `@scope` rules also depend on where their roots are.
fn depends_on_other_roots(rule: &Rule) -> bool {
    !matches!(rule.scope, RuleScope::Document) || !rule.css_scopes.is_empty() || rule.part.is_some()
}

/// What every style of a set depends on.
#[derive(Clone)]
struct Inputs {
    document_base_url: String,
    resolution_dppx: f32,
}

type StylePair = (Arc<ComputedStyle>, Arc<ComputedStyle>);

#[derive(Default)]
pub(super) struct RememberedStyles {
    inputs: Option<Inputs>,
    elements: NodeMap<(NodeId, Option<PseudoElement>), Remembered>,
    /// Whether two parent styles leave their children the same, by their addresses.
    parents: NodeMap<(usize, usize), (StylePair, bool)>,
    /// The style of every text below a parent style, by its address.
    texts: NodeMap<usize, StylePair>,
    texts_kept: usize,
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
        self.elements.remove(&(node, None));
        for pseudo in [
            PseudoElement::Before,
            PseudoElement::After,
            PseudoElement::Placeholder,
        ] {
            self.elements.remove(&(node, Some(pseudo)));
        }
    }

    /// Lets go of the styles that were only kept for comparing parents.
    pub(super) fn finish_traversal(&mut self) {
        self.parents.clear();
        // An entry whose parent style is used nowhere else is not found again.
        if self.texts.len() > 2 * self.texts_kept + 256 {
            self.texts
                .retain(|_, (parent, _)| Arc::strong_count(parent) > 1);
            self.texts_kept = self.texts.len();
        }
    }

    /// Whether children inherit the same from both, apart from custom properties and zoom.
    fn leave_the_same(&mut self, before: &Arc<ComputedStyle>, now: &Arc<ComputedStyle>) -> bool {
        self.compared(before, now, || {
            let mut inherited = ComputedStyle::inherit_from(Some(&**before));
            inherited.custom_properties = Arc::clone(&now.custom_properties);
            inherited == ComputedStyle::inherit_from(Some(&**now))
                // Table rows and cells take it by the user agent's rules.
                && before.vertical_align == now.vertical_align
        })
    }

    fn compared(
        &mut self,
        before: &Arc<ComputedStyle>,
        now: &Arc<ComputedStyle>,
        compare: impl FnOnce() -> bool,
    ) -> bool {
        if self.parents.len() >= MAX_COMPARED_PARENTS {
            self.parents.clear();
        }
        let key = (Arc::as_ptr(before) as usize, Arc::as_ptr(now) as usize);
        self.parents
            .entry(key)
            .or_insert_with(|| ((Arc::clone(before), Arc::clone(now)), compare()))
            .1
    }
}

impl StyleSet {
    pub(super) fn compute_style(
        &self,
        node: &NodeRef,
        parent: Option<&Arc<ComputedStyle>>,
    ) -> Arc<ComputedStyle> {
        let Some(parent) = parent.filter(|_| self.is_rememberable(node)) else {
            return Arc::new(self.cascade_style(node, parent.map(Arc::as_ref)));
        };
        let matching = self.matching_rules(node, None);
        self.remembered_style(node, None, parent, &matching, || {
            self.cascade_matching(node, Some(&**parent), &matching)
        })
    }

    /// The style of a text whose style comes from `parent` alone.
    pub(super) fn text_style(
        &self,
        node: &NodeRef,
        parent: &Arc<ComputedStyle>,
    ) -> Arc<ComputedStyle> {
        let mut remembered = self.remembered.borrow_mut();
        self.sync_remembered_inputs(&mut remembered);
        let key = Arc::as_ptr(parent) as usize;
        if let Some((_, style)) = remembered.texts.get(&key) {
            #[cfg(debug_assertions)]
            assert_eq!(**style, self.cascade_style(node, Some(parent)));
            return Arc::clone(style);
        }
        let style = Arc::new(self.cascade_style(node, Some(parent)));
        if !style.uses_viewport {
            let pair = (Arc::clone(parent), Arc::clone(&style));
            remembered.texts.insert(key, pair);
        }
        style
    }

    /// The style of an element that is restyled only because its parent's style changed: the
    /// remembered one, if it has the inheritance to match. The same rules still match it.
    pub(super) fn inheriting_style(
        &self,
        node: &NodeRef,
        parent: &Arc<ComputedStyle>,
    ) -> Option<Arc<ComputedStyle>> {
        if !self.is_rememberable(node) {
            return None;
        }
        let current = self.styles.get(&node_id(node))?;
        let mut remembered = self.remembered.borrow_mut();
        self.sync_remembered_inputs(&mut remembered);
        let key = (node.id(), None);
        let mut entry = remembered.elements.remove(&key)?;
        // A style taken over from a sibling since then may come from other rules.
        let usable = Arc::ptr_eq(&entry.style, current)
            && entry.version == node.own_mutation_version()
            && (!entry.reads.viewport
                || entry.viewport == (self.viewport_width, self.viewport_height))
            && self.adopt_parent(&mut remembered, &mut entry, parent);
        let style = usable.then(|| Arc::clone(&entry.style));
        #[cfg(debug_assertions)]
        if let Some(style) = &style {
            assert_eq!(
                **style,
                self.cascade_style(node, Some(parent)),
                "inheriting style differs from a full cascade for {:?}",
                node.tag_name()
            );
        }
        remembered.elements.insert(key, entry);
        style
    }

    /// The style of `node` or its `pseudo`: an earlier one if `cascade` would only repeat it.
    pub(super) fn remembered_style(
        &self,
        node: &NodeRef,
        pseudo: Option<PseudoElement>,
        parent: &Arc<ComputedStyle>,
        matching: &[&Rule],
        cascade: impl Fn() -> ComputedStyle,
    ) -> Arc<ComputedStyle> {
        if matching.iter().any(|rule| depends_on_other_roots(rule)) {
            return Arc::new(cascade());
        }
        let key = (node.id(), pseudo);
        let version = node.own_mutation_version();
        let viewport = (self.viewport_width, self.viewport_height);
        let mut remembered = self.remembered.borrow_mut();
        self.sync_remembered_inputs(&mut remembered);
        let entry = remembered.elements.remove(&key);
        if let Some(mut entry) = entry {
            if entry.has_inputs(version, viewport, matching)
                && self.adopt_parent(&mut remembered, &mut entry, parent)
            {
                let style = Arc::clone(&entry.style);
                #[cfg(debug_assertions)]
                assert_eq!(
                    *style,
                    cascade(),
                    "remembered style differs from a full cascade for {:?} {pseudo:?}",
                    node.tag_name()
                );
                #[cfg(test)]
                {
                    remembered.reused += 1;
                }
                remembered.elements.insert(key, entry);
                return style;
            }
            let (style, reads) = style_reads::record(&cascade);
            // The same allocation for an equal style lets the element's children keep theirs.
            let style = if *entry.style == style {
                entry.style
            } else {
                Arc::new(style)
            };
            return remembered.remember(key, version, parent, matching, reads, viewport, style);
        }
        let (style, reads) = style_reads::record(&cascade);
        remembered.remember(
            key,
            version,
            parent,
            matching,
            reads,
            viewport,
            Arc::new(style),
        )
    }

    /// Makes `entry` the style below `parent`, unless that takes a cascade.
    fn adopt_parent(
        &self,
        remembered: &mut RememberedStyles,
        entry: &mut Remembered,
        parent: &Arc<ComputedStyle>,
    ) -> bool {
        if Arc::ptr_eq(&entry.parent, parent) {
            return true;
        }
        if !entry.reads.hold_for(&parent.custom_properties)
            || entry.reads.parent
            || !remembered.leave_the_same(&entry.parent, parent)
        {
            return false;
        }
        // It declares no custom property, so it inherits its parent's.
        let zoom = zoom::combine(parent.effective_zoom, entry.style.zoom);
        if !Arc::ptr_eq(&entry.style.custom_properties, &parent.custom_properties)
            || entry.style.effective_zoom != zoom
        {
            let mut style = ComputedStyle::clone(&entry.style);
            style.custom_properties = Arc::clone(&parent.custom_properties);
            if style.effective_zoom != zoom {
                style.effective_zoom = zoom;
                // Zoom only decides which device pixel borders end on.
                if let Some(widths) = &entry.reads.unsnapped_borders {
                    style.border_width = widths.clone();
                    style.snap_border_widths(self.resolution_dppx * zoom);
                }
            }
            let style = Arc::new(style);
            // Its children's parents then need no comparison.
            remembered.compared(&entry.style, &style, || true);
            entry.style = style;
        }
        entry.parent = Arc::clone(parent);
        true
    }

    fn sync_remembered_inputs(&self, remembered: &mut RememberedStyles) {
        let current = remembered.inputs.as_ref().is_some_and(|inputs| {
            inputs.document_base_url == self.document_base_url
                && inputs.resolution_dppx == self.resolution_dppx
        });
        if !current {
            remembered.elements.clear();
            remembered.texts.clear();
            remembered.inputs = Some(Inputs {
                document_base_url: self.document_base_url.clone(),
                resolution_dppx: self.resolution_dppx,
            });
        }
    }

    /// Whether `node`'s style depends, besides its parent style and matched rules, only on its
    /// own attributes: not on native state, effects, or how its parent presents it.
    pub(super) fn is_rememberable(&self, node: &NodeRef) -> bool {
        let Some(element) = node.element() else {
            return false;
        };
        if element.shadow_root.borrow().is_some()
            || element.animation_style.borrow().is_some()
            || element.transition_style.borrow().is_some()
            || element.composited_effects.borrow().is_some()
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

impl RememberedStyles {
    #[expect(clippy::too_many_arguments, reason = "the fields of one entry")]
    fn remember(
        &mut self,
        key: (NodeId, Option<PseudoElement>),
        version: u64,
        parent: &Arc<ComputedStyle>,
        matching: &[&Rule],
        reads: StyleReads,
        viewport: (f32, f32),
        style: Arc<ComputedStyle>,
    ) -> Arc<ComputedStyle> {
        if self.elements.len() >= MAX_REMEMBERED {
            self.elements.clear();
        }
        self.elements.insert(
            key,
            Remembered {
                version,
                parent: Arc::clone(parent),
                rules: matching
                    .iter()
                    .map(|rule| (rule.payload(), rule.layer_rank))
                    .collect(),
                reads,
                viewport,
                style: Arc::clone(&style),
            },
        );
        style
    }
}

#[cfg(test)]
mod tests;
