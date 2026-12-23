//! Styles computed on demand for script queries, kept across DOM changes that cannot reach them.
//
// The set holds only elements a query asked about and their composed ancestors. A DOM change
// therefore evicts instead of recomputing: the roots an invalidation names are resolved exactly
// like the rendering cascade resolves them, whole subtrees are dropped, and an element root is
// recomputed only when it is cached, keeping its descendants when its own style is unchanged.
use super::*;
use crate::engine::invalidation::RenderInvalidation;

impl StyleSet {
    pub(crate) fn clear_computed_styles(&mut self) {
        self.has_results.clear();
        self.styles.clear();
        self.layout_generations.clear();
        self.pseudo_styles.clear();
        self.generated_styles.clear();
        self.generated_nodes.clear();
        self.detached_styles.clear();
        self.animation_candidates.clear();
        self.remembered.borrow_mut().finish_traversal();
    }

    /// Continues in another media environment, such as a resized window. The styles that the
    /// change leaves alone are found again instead of computed.
    pub(crate) fn change_environment(
        &mut self,
        document: &NodeRef,
        document_base_url: &str,
        external_stylesheets: &[StylesheetSource],
        environment: MediaEnvironment,
    ) {
        self.compiled = sheets::collect(
            document,
            document_base_url,
            external_stylesheets,
            environment,
        );
        self.document_base_url = document_base_url.to_string();
        self.viewport_width = environment.viewport_width;
        self.viewport_height = environment.viewport_height;
        self.resolution_dppx = environment.resolution_dppx;
        self.clear_computed_styles();
    }

    /// `node`'s style, computed with its uncached composed ancestors when needed. Pseudo-element
    /// styles are computed by the query that asks for one.
    pub(crate) fn computed_style_for_node(&mut self, node: &NodeRef) -> Option<&ComputedStyle> {
        self.style_through_ancestors(node, false)
    }

    /// `computed_style_for_node`, or `None` when `node` or an ancestor has `display: none`.
    /// Nothing below that ancestor is styled: closed menus can hold most of a document.
    pub(crate) fn rendered_style_for_node(&mut self, node: &NodeRef) -> Option<&ComputedStyle> {
        self.style_through_ancestors(node, true)
    }

    fn style_through_ancestors(
        &mut self,
        node: &NodeRef,
        rendered_only: bool,
    ) -> Option<&ComputedStyle> {
        if rendered_only && let Some(rendered) = self.known_rendered(node) {
            return rendered
                .then(|| self.styles.get(&node_id(node)).map(Arc::as_ref))
                .flatten();
        }
        if rendered_only || !self.styles.contains_key(&node_id(node)) {
            let mut ancestors = std::iter::successors(Some(node.clone()), Node::composed_parent)
                .collect::<Vec<_>>();
            ancestors.reverse();
            let detached = ancestors
                .first()
                .is_none_or(|root| !matches!(root.data, NodeData::Document));
            let mut parent_style = None;
            for ancestor in ancestors {
                let id = node_id(&ancestor);
                let style = match self.styles.get(&id) {
                    Some(style) => Arc::clone(style),
                    None => {
                        let style = self.compute_style(&ancestor, parent_style.as_ref());
                        self.layout_generations.mark(&ancestor);
                        self.styles.insert(id, Arc::clone(&style));
                        self.style_log.record(id);
                        if detached {
                            self.detached_styles.push(id);
                        }
                        style
                    }
                };
                if rendered_only && style.display == Display::None {
                    return None;
                }
                parent_style = Some(style);
            }
        }
        self.styles.get(&node_id(node)).map(Arc::as_ref)
    }

    /// Whether `node` is rendered, if the styles of it and its ancestors are up to date.
    fn known_rendered(&self, node: &NodeRef) -> Option<bool> {
        let mut rendered = true;
        let mut current = Some(node.clone());
        while let Some(node) = current {
            rendered &= self.styles.get(&node_id(&node))?.display != Display::None;
            current = Node::composed_parent(&node);
        }
        Some(rendered)
    }

    /// Whether the style of `node` is up to date and hides its whole subtree.
    pub(crate) fn is_known_hidden(&self, node: &NodeRef) -> bool {
        self.styles
            .get(&node_id(node))
            .is_some_and(|style| style.display == Display::None)
    }

    /// Drops the styles of nodes outside the document tree. Their changes are not recorded.
    pub(crate) fn discard_detached_styles(&mut self) {
        for id in std::mem::take(&mut self.detached_styles) {
            self.forget_style(id);
        }
    }

    /// Drops every style that `invalidation` can have changed.
    pub(crate) fn discard_invalidated_styles(
        &mut self,
        document: &NodeRef,
        invalidation: &RenderInvalidation,
    ) {
        for &removed in &invalidation.removed_nodes {
            self.forget_style(removed);
        }
        if invalidation.is_empty() {
            return;
        }
        if self.styles.is_empty() {
            self.animation_candidates.clear();
            return;
        }
        // Parts, slots, hosts and scopes have selector graphs the bounded scopes do not follow.
        if self.compiled.cross_tree_or_scoped || invalidation.roots.contains(&document.id()) {
            self.clear_computed_styles();
            return;
        }
        let dom = Dom::from_existing_document(
            document.clone(),
            html5ever::tree_builder::QuirksMode::NoQuirks,
        );
        let mut subtrees = dom.find_nodes_in_order(&invalidation.roots);
        let mut elements = Vec::new();
        self.resolve_attribute_changes(
            &dom,
            &invalidation.attribute_changes,
            &mut subtrees,
            &mut elements,
        );
        self.resolve_child_list_changes(
            &dom,
            &invalidation.child_list_roots,
            &invalidation.removed_nodes,
            &mut subtrees,
            &mut elements,
        );
        self.resolve_element_roots(&invalidation.element_roots, &mut subtrees, &mut elements);
        let dependencies = &self.compiled.nonlocal_dependencies;
        if dependencies.needs_document_refresh(invalidation.impact) {
            let changed = subtrees
                .iter()
                .chain(&elements)
                .cloned()
                .collect::<Vec<_>>();
            let Some(relational) = dependencies.relational_roots(&changed, &self.has_results)
            else {
                self.clear_computed_styles();
                return;
            };
            subtrees.extend(relational.roots);
            for root in &subtrees {
                self.discard_effect_styles(root);
            }
            // Styles computed from here on see these results until the next change.
            self.has_results.extend(relational.results);
        } else {
            for root in &subtrees {
                self.discard_effect_styles(root);
            }
        }
        // Ancestors first: a changed element drops its descendants, and one below a dropped
        // element is no longer cached.
        elements.sort_by_cached_key(|node| {
            std::iter::successors(Some(node.clone()), Node::composed_parent).count()
        });
        for element in &elements {
            self.animation_candidates.remove(&node_id(element));
            self.recheck_cached_element(element);
        }
    }

    /// Recomputes a cached element whose own selector matching may have changed.
    fn recheck_cached_element(&mut self, element: &NodeRef) {
        let id = node_id(element);
        let Some(previous) = self.styles.get(&id).cloned() else {
            return;
        };
        let parent = Node::composed_parent(element);
        let parent = parent.and_then(|parent| self.styles.get(&node_id(&parent)).cloned());
        if self.compute_style(element, parent.as_ref()) == previous {
            // The rules of its pseudo-elements may still match differently.
            self.remove_generated_pseudos(&HashSet::from([id]));
        } else {
            self.discard_effect_styles(element);
        }
    }

    /// `may_have_css_animation`, remembered until a change can reach the element. Discovery asks
    /// it of the whole document after every change.
    pub(crate) fn is_animation_candidate(&mut self, node: &NodeRef) -> bool {
        let id = node_id(node);
        if let Some(&candidate) = self.animation_candidates.get(&id) {
            return candidate;
        }
        let candidate = self.may_have_css_animation(node);
        self.animation_candidates.insert(id, candidate);
        candidate
    }

    /// Forgets remembered candidates once most belong to nodes that left the document.
    pub(crate) fn trim_animation_candidates(&mut self, live: usize) {
        if self.animation_candidates.len() > live.saturating_mul(2).saturating_add(1024) {
            self.animation_candidates.clear();
        }
    }

    fn forget_style(&mut self, id: NodeId) {
        self.animation_candidates.remove(&id);
        self.remembered.borrow_mut().forget(id);
        if self.styles.remove(&id).is_some() {
            self.layout_generations.forget(id);
            self.remove_generated_pseudos(&HashSet::from([id]));
        }
    }
}
