//! What a recomputed style means for the layout and paint that follow a refresh.
use super::*;
use crate::engine::css::cascade::pseudo::PseudoChanges;

impl StyleRefreshStats {
    /// Includes a style that differs from `previous`, or is the element's first.
    pub(super) fn include_changed_style(
        &mut self,
        node: &NodeRef,
        previous: Option<&ComputedStyle>,
        style: &ComputedStyle,
    ) {
        self.first_changed_node.get_or_insert(node.id());
        self.changed_styles += 1;
        let Some(previous) = previous else {
            self.layout_changed = true;
            self.non_deferable_paint_changes = true;
            self.opacity_only = false;
            self.text_color_only = false;
            self.transform_only = false;
            return;
        };
        // Each comparison walks much of a ~3 KB style. A restyle after a stylesheet
        // arrives changes most styles, so skip the ones whose flag is already settled.
        if !self.layout_changed {
            self.layout_changed = !previous.layout_equivalent(style);
        }
        if !self.non_deferable_paint_changes {
            self.non_deferable_paint_changes = !previous.deferred_paint_equivalent(style);
        }
        if self.opacity_only {
            self.opacity_only = previous.retained_opacity_equivalent(style);
        }
        if self.transform_only && !previous.differs_only_in_variables(style) {
            self.transform_only = previous.retained_transform_equivalent(style);
            self.changed_transforms += 1;
        }
        if self.text_color_only {
            self.text_color_only =
                previous.text_color_equivalent(style) && !paints_color_outside_text(node);
        }
    }

    pub(super) fn include_pseudo_changes(&mut self, origin: &NodeRef, changes: &PseudoChanges) {
        self.layout_changed |= changes.layout_changed;
        self.non_deferable_paint_changes |= changes.paint_changed;
        self.opacity_only &= !changes.paint_changed;
        self.text_color_only &= !changes.paint_changed;
        self.transform_only &= !changes.paint_changed;
        if changes.paint_changed {
            self.first_changed_node.get_or_insert(origin.id());
        }
    }
}
