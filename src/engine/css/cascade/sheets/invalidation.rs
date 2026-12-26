//! Rule invalidation is a request to check inputs, not proof that every rule changed.
use super::*;
use crate::engine::dom::node::NodeSet;
use crate::engine::invalidation::RenderInvalidation;
mod environment;
mod rule_diff;
#[cfg(test)]
mod tests;

/// What one refresh restyles.
#[derive(Default)]
struct DirtyElements {
    /// Restyled with everything below them.
    roots: Vec<NodeRef>,
    /// Restyled alone; what is below follows only when their own style changes.
    elements: Vec<NodeRef>,
    has_mutation_roots: bool,
}

impl StyleSet {
    pub(crate) fn refresh_rules_after_invalidation(
        &mut self,
        dom: &Dom,
        base_url: &str,
        sources: &[StylesheetSource],
        environment: MediaEnvironment,
        invalidation: &RenderInvalidation,
    ) -> StyleRefreshStats {
        let compiled = collect(&dom.document, base_url, sources, environment);
        // Sharing requires exact source text, source order, URLs, shadow scope and media
        // answers. Values can still use the viewport, so a new one restyles below. Inline
        // declarations also resolve URLs against the document base. A document root means
        // everything.
        let bounded = self.resolution_dppx == environment.resolution_dppx
            && self.document_base_url == base_url
            && !invalidation.roots.contains(&dom.document.id());
        let resized = bounded && !self.is_for_viewport(environment);
        if bounded {
            let mut dirty = DirtyElements::default();
            if resized {
                // The elements whose styles used the old size, found before it is replaced.
                self.viewport_width = environment.viewport_width;
                self.viewport_height = environment.viewport_height;
                dirty.elements = self.viewport_users(dom);
            }
            // An identical rule set does not make DOM changes a no-op: refresh every dirty
            // subtree, including inheritance, structural selectors and generated content.
            if Rc::ptr_eq(&compiled, &self.compiled) && (resized || !invalidation.is_empty()) {
                let fallbacks = self.resolve_attributes(dom, invalidation, &mut dirty);
                self.resolve_structure(dom, invalidation, &mut dirty);
                return self.refresh_dirty(dom, invalidation, &dirty, resized, fallbacks);
            }
            // A changed rule set whose difference is whole, keyed rules restyles only the
            // subjects of those rules plus the mutation roots.
            if let Some(diff) =
                rule_diff::changed_rule_subjects(&self.compiled, &compiled, &dom.document)
            {
                let fallbacks =
                    self.use_changed_rules(dom, compiled, diff, invalidation, &mut dirty);
                return self.refresh_dirty(dom, invalidation, &dirty, resized, fallbacks);
            }
        }
        let mut stats = self.rebuild_rules_for_media_environment(
            dom,
            base_url,
            sources,
            environment,
            &invalidation.removed_nodes,
        );
        stats.layout_changed |= resized;
        stats.non_deferable_paint_changes |= resized;
        stats
    }

    /// Replaces the rules and adds the elements the difference and the mutations can restyle.
    fn use_changed_rules(
        &mut self,
        dom: &Dom,
        compiled: Rc<CompiledRules>,
        diff: rule_diff::RuleDiff,
        invalidation: &RenderInvalidation,
        dirty: &mut DirtyElements,
    ) -> InvalidationFallbacks {
        // Resolve class changes against the outgoing rules too: a removed rule may have
        // matched through a token that changed in the same checkpoint.
        let outgoing = self.resolve_attributes(dom, invalidation, dirty);
        self.use_rules(compiled);
        let incoming = self.resolve_attributes(dom, invalidation, dirty);
        let mut fallbacks = outgoing.saturating_add(incoming);
        fallbacks.rule_diff_subtrees += diff.subtrees.len() as u64;
        // Unchanged rules are all in the new set, so the new rules bound what an inserted
        // or removed child can restyle; elements a changed rule may match are subjects.
        self.resolve_structure(dom, invalidation, dirty);
        dirty.roots.extend(diff.subtrees);
        // Remembered :has() results follow the anchor order of the rules with :has(), so
        // relational changes also keep every key-matched subject.
        if diff.relational {
            self.has_results.clear();
            dirty.elements.extend(diff.subjects);
        } else {
            let subjects = self.subjects_matched_by(&diff.changed, diff.subjects);
            dirty.elements.extend(subjects);
        }
        fallbacks
    }

    /// Adds what the attribute changes can restyle under the current rules, after the
    /// mutation roots on the first call.
    fn resolve_attributes(
        &self,
        dom: &Dom,
        invalidation: &RenderInvalidation,
        dirty: &mut DirtyElements,
    ) -> InvalidationFallbacks {
        if !std::mem::replace(&mut dirty.has_mutation_roots, true) {
            dirty.roots = dom.find_nodes_in_order(&invalidation.roots);
        }
        let changes = &invalidation.attribute_changes;
        self.resolve_attribute_changes(dom, changes, &mut dirty.roots, &mut dirty.elements)
    }

    /// Adds what inserted and removed children and changed elements can restyle.
    fn resolve_structure(
        &self,
        dom: &Dom,
        invalidation: &RenderInvalidation,
        dirty: &mut DirtyElements,
    ) {
        let DirtyElements {
            roots, elements, ..
        } = dirty;
        self.resolve_child_list_changes(
            dom,
            &invalidation.child_list_roots,
            &invalidation.removed_nodes,
            roots,
            elements,
        );
        self.resolve_element_roots(&invalidation.element_roots, roots, elements);
    }

    fn refresh_dirty(
        &mut self,
        dom: &Dom,
        invalidation: &RenderInvalidation,
        dirty: &DirtyElements,
        resized: bool,
        fallbacks: InvalidationFallbacks,
    ) -> StyleRefreshStats {
        let (removed_styles, removed_generated) = self.prune_uncomposed_styles(dom);
        let mut stats = self.refresh_subtrees_after_invalidation(
            &dom.document,
            &dirty.roots,
            &dirty.elements,
            &invalidation.removed_nodes,
            invalidation.impact,
        );
        stats.removed_styles += removed_styles;
        // Used sizes can follow the viewport although every computed style stays equal.
        let boxes_changed = resized || removed_styles != 0 || removed_generated;
        stats.layout_changed |= boxes_changed;
        stats.non_deferable_paint_changes |= boxes_changed;
        stats.invalidation_fallbacks = fallbacks;
        stats
    }

    /// The elements whose own or generated style was computed from the viewport.
    fn viewport_users(&self, dom: &Dom) -> Vec<NodeRef> {
        let users = self
            .styles
            .iter()
            .filter(|(_, style)| style.uses_viewport)
            .map(|(node, _)| *node)
            .chain(
                self.pseudo_styles
                    .iter()
                    .filter(|(_, style)| style.uses_viewport)
                    .map(|((origin, _), _)| *origin),
            )
            .collect::<Vec<_>>();
        dom.find_nodes_in_order(&users)
    }

    pub(super) fn prune_uncomposed_styles(&mut self, dom: &Dom) -> (usize, bool) {
        // Attaching a shadow tree can leave the rule inputs identical while changing which
        // nodes participate in the composed tree. Drop stale light-DOM/pseudo entries even
        // without an explicit removal log, so later CSSOM queries hydrate them afresh.
        let composed = Node::composed_descendants(&dom.document)
            .map(|node| node.id())
            .collect::<NodeSet<_>>();
        let previous_count = self.styles.len();
        let previous_generated_count = self.generated_nodes.len();
        self.styles.retain(|node, _| composed.contains(node));
        self.layout_generations
            .retain(|node| composed.contains(node));
        self.pseudo_styles
            .retain(|(origin, _), _| composed.contains(origin));
        self.generated_nodes
            .retain(|(origin, _), _| composed.contains(origin));
        let generated = self
            .generated_nodes
            .values()
            .flat_map(Node::descendants)
            .map(|node| node.id())
            .collect::<NodeSet<_>>();
        self.generated_styles
            .retain(|node, _| generated.contains(node));
        (
            previous_count - self.styles.len(),
            previous_generated_count != self.generated_nodes.len(),
        )
    }
}
