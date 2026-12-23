//! DOM mutation admission, invalidation, and animation discovery metadata.
use super::*;

impl HostState {
    pub(in crate::engine::script) fn record_mutation(
        &mut self,
        target: Option<&NodeRef>,
        kind: MutationKind<'_>,
    ) {
        let requires_render = target.is_some_and(|target| self.mutation_requires_render(target));
        self.record_mutation_with_render(target, kind, requires_render);
    }

    /// A text change of an element that had text and still has.
    pub(in crate::engine::script) fn record_refilled_text(&mut self, target: Option<&NodeRef>) {
        let kind = MutationKind::TextChildren;
        let revision = self.css_animation_revision;
        let kept = self.keeps_every_style(target, kind, true);
        self.record_mutation(target, kind);
        if kept {
            self.css_animation_revision = revision;
        }
    }

    pub(in crate::engine::script) fn record_mutation_with_render(
        &mut self,
        target: Option<&NodeRef>,
        kind: MutationKind<'_>,
        requires_render: bool,
    ) {
        self.mutation_count += 1;
        self.task_mutations.record(kind);
        if let Some(target) = target
            && matches!(kind, MutationKind::Attribute("style"))
        {
            self.inline_transitions.style_changed(target);
        }
        self.invalidate_style_rules_for_mutation(target, kind);
        if requires_render {
            if !self.keeps_every_style(target, kind, false) {
                self.css_animation_revision = self.css_animation_revision.wrapping_add(1);
            }
            if let Some(target) = target
                && kind == MutationKind::Attribute("style")
                && self.inline_style_uses_target_scope()
            {
                self.pending_invalidation
                    .record_selector_independent_style(&self.document, target);
                self.pending_layout_invalidation
                    .record_selector_independent_style(&self.document, target);
                self.record_script_style_change(Some(target), |changes, document| {
                    changes.record_selector_independent_style(document, target);
                });
            } else {
                self.pending_invalidation
                    .record(&self.document, target, kind);
                self.pending_layout_invalidation
                    .record(&self.document, target, kind);
                self.record_script_style_mutation(target, kind);
            }
            self.timers.request_render();
        } else if target.is_some() {
            self.unrendered_mutation_count += 1;
        }
    }

    /// A `class` write whose token set changed. The cascade bounds its restyle scope from the
    /// rules that mention those tokens; other attribute writes keep the parent-subtree root.
    pub(in crate::engine::script) fn record_class_mutation(
        &mut self,
        target: &NodeRef,
        tokens: Vec<String>,
        requires_render: bool,
    ) {
        let kind = MutationKind::Attribute("class");
        self.mutation_count += 1;
        self.task_mutations.record(kind);
        self.invalidate_style_rules_for_mutation(Some(target), kind);
        if requires_render {
            self.css_animation_revision = self.css_animation_revision.wrapping_add(1);
            self.pending_invalidation
                .record_class_change(&self.document, target, tokens.clone());
            self.pending_layout_invalidation.record_class_change(
                &self.document,
                target,
                tokens.clone(),
            );
            self.record_script_style_change(Some(target), |changes, document| {
                changes.record_class_change(document, target, tokens);
            });
            self.timers.request_render();
        } else {
            self.unrendered_mutation_count += 1;
        }
    }

    pub(in crate::engine::script) fn begin_task(&mut self) {
        self.idle_callbacks.interrupt();
        self.begin_idle_task();
    }

    pub(in crate::engine::script) fn begin_idle_task(&mut self) {
        self.task_mutations.reset();
        self.task_started = Some(Instant::now());
    }

    pub(in crate::engine::script) fn invalidate_previous_parent(
        &mut self,
        target: &NodeRef,
        moved: &NodeRef,
        kind: MutationKind<'_>,
    ) {
        // Pre-insertion removes the child from its old parent. Only a connected old parent
        // affects rendering; detached staging fragments must not widen the dirty root set.
        // Conversely, moving into a detached tree must still render the connected removal.
        // https://dom.spec.whatwg.org/#concept-node-insert
        if !self.mutation_requires_render(target) {
            return;
        }
        self.invalidate_style_rules_for_mutation(Some(target), kind);
        self.pending_invalidation
            .record(&self.document, Some(target), kind);
        self.pending_layout_invalidation
            .record(&self.document, Some(target), kind);
        self.record_script_style_mutation(Some(target), kind);
        if !self.is_connected(moved) {
            self.record_removed_subtree(moved);
        } else if self.mutation_requires_render(moved) {
            // A moved subtree keeps styles computed under its old ancestors; its new parent's
            // child-list root may be bounded to new children, so restyle it as a whole.
            self.pending_invalidation.extend(&self.document, moved);
            self.pending_layout_invalidation
                .extend(&self.document, moved);
            self.record_script_style_change(Some(moved), |changes, document| {
                changes.extend(document, moved);
            });
        }
        self.timers.request_render();
    }

    pub(in crate::engine::script) fn record_removed_subtree(&mut self, root: &NodeRef) {
        self.pending_invalidation.record_removed_subtree(root);
        self.pending_layout_invalidation
            .record_removed_subtree(root);
        self.record_script_style_change(None, |changes, _| changes.record_removed_subtree(root));
    }

    pub(in crate::engine::script) fn mutation_requires_render(&self, target: &NodeRef) -> bool {
        let mut current = Some(target.clone());
        let mut connected = false;
        while let Some(node) = current {
            if node.tag_name() == Some("script") {
                return false;
            }
            if node.id() == self.document.id() {
                connected = true;
                break;
            }
            current = node.shadow_including_parent();
        }
        connected
    }

    pub(in crate::engine::script) fn is_connected(&self, node: &NodeRef) -> bool {
        let mut current = Some(node.clone());
        while let Some(node) = current {
            if node.id() == self.document.id() {
                return true;
            }
            current = node.shadow_including_parent();
        }
        false
    }
}
