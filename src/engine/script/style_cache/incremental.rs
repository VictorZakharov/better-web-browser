//! Keeps the script style caches across DOM changes that a recorded mutation bounds.
//
// `getComputedStyle`, animation discovery and `offsetParent` share on-demand style sets. A page
// that writes to its document every frame would otherwise restyle every queried element every
// frame. The mutations recorded for rendering also name what the caches must drop; the DOM's own
// change versions verify that no changed node was missed, and an unrecorded change drops all.
use super::*;
use crate::engine::script::render_invalidation::PendingInvalidation;
use std::collections::HashSet;

#[derive(Default)]
pub(in crate::engine::script) struct ScriptStyleChanges {
    pending: PendingInvalidation,
    /// Nodes named by a recorded mutation.
    targets: HashSet<NodeId>,
    /// A change without a bounded scope.
    everything: bool,
}

impl HostState {
    pub(in crate::engine::script) fn record_script_style_mutation(
        &mut self,
        target: Option<&NodeRef>,
        kind: MutationKind<'_>,
    ) {
        // `effect_style_changed` already applied this write to a cache at the current version.
        let current = self.document.document_mutation_version();
        if kind == MutationKind::StyleOverlay
            && [&self.computed_styles, &self.offset_parent_styles]
                .into_iter()
                .flatten()
                .all(|(version, _)| *version == current)
        {
            return;
        }
        // Control and focus state reach other elements (radio groups, `:focus-within`) that the
        // record does not name.
        if matches!(
            kind,
            MutationKind::State | MutationKind::Stylesheet | MutationKind::Viewport
        ) {
            self.script_style_changes.everything = true;
            return;
        }
        self.record_script_style_change(target, |changes, document| {
            changes.record(document, target, kind);
        });
    }

    pub(in crate::engine::script) fn record_script_style_change(
        &mut self,
        target: Option<&NodeRef>,
        record: impl FnOnce(&mut PendingInvalidation, &NodeRef),
    ) {
        if self.computed_styles.is_none() && self.offset_parent_styles.is_none() {
            return;
        }
        let changes = &mut self.script_style_changes;
        if changes.everything {
            return;
        }
        changes.targets.extend(target.map(|target| target.id()));
        record(&mut changes.pending, &self.document);
    }

    /// Brings both caches up to the document's current version.
    pub(in crate::engine::script) fn apply_script_style_changes(&mut self) {
        let changes = std::mem::take(&mut self.script_style_changes);
        let version = self.document.document_mutation_version();
        let mut invalidation = None;
        for cache in [&mut self.computed_styles, &mut self.offset_parent_styles] {
            let Some((cached_version, styles)) = cache else {
                continue;
            };
            if *cached_version == version && changes.targets.is_empty() {
                continue;
            }
            if changes.everything
                || !changes_are_recorded(&self.document, *cached_version, &changes.targets)
            {
                styles.clear_computed_styles();
            } else {
                styles.discard_detached_styles();
                styles.discard_invalidated_styles(
                    &self.document,
                    invalidation.get_or_insert_with(|| changes.pending.snapshot(0)),
                );
            }
            *cached_version = version;
        }
    }
}

/// Whether every node of the document that changed after `version` is a recorded target or a
/// child of one (a moved or inserted node is marked together with its parent).
fn changes_are_recorded(document: &NodeRef, version: u64, targets: &HashSet<NodeId>) -> bool {
    let mut pending = vec![(document.clone(), false)];
    while let Some((node, parent_recorded)) = pending.pop() {
        if node.subtree_mutation_version() <= version {
            continue;
        }
        let recorded = targets.contains(&node.id());
        if node.own_mutation_version() > version && !recorded && !parent_recorded {
            return false;
        }
        pending.extend(
            node.children
                .borrow()
                .iter()
                .chain(node.shadow_root().as_ref())
                .map(|child| (child.clone(), recorded)),
        );
    }
    true
}

#[cfg(test)]
mod tests;
