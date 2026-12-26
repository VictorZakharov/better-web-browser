//! Patch an existing group without changing its bounds, children or paint order.
//! https://www.w3.org/TR/css-color-4/#transparency
use super::*;
use crate::engine::invalidation::RenderInvalidation;

#[cfg(test)]
mod tests;

impl LayoutOutput {
    /// The caller must exclude pending resources, viewport changes and frame layout.
    /// Validate the entire checkpoint before changing any retained paint item.
    pub(crate) fn try_refresh_opacity(
        &mut self,
        page: &Page,
        viewport: [f32; 3],
        invalidation: &RenderInvalidation,
        stats: &crate::engine::StyleRefreshStats,
    ) -> bool {
        if !stats.opacity_only
            || stats.changed_styles == 0
            || stats.full_rebuild
            || stats.layout_changed
            || stats.removed_styles != 0
            || !invalidation.impact.is_style_only()
            || invalidation.rebuild_style_rules
            || !invalidation.removed_nodes.is_empty()
        {
            return false;
        }
        let Some(styles) = page.cached_style_for_viewport(viewport[2], viewport[1]) else {
            return false;
        };
        let Some(changes) = changed_opacities(&self.items, styles) else {
            return false;
        };
        // Inline fragments and generated boxes have separate paint ownership. An
        // unrepresented changed owner, including a hidden box, takes normal layout.
        let changed_nodes: HashSet<_> = changes.iter().map(|(node, ..)| *node).collect();
        if changed_nodes.len() != stats.changed_styles {
            return false;
        }
        for (_, index, value) in changes {
            if let DisplayItem::BeginOpacity { opacity, .. } = &mut self.items[index] {
                *opacity = value;
            }
        }
        true
    }
}

/// The opacity groups whose value changed, with their node, index and new opacity, or `None`
/// when one of them has no style or is no group any more.
fn changed_opacities(
    items: &[DisplayItem],
    styles: &StyleSet,
) -> Option<Vec<(NodeId, usize, f32)>> {
    let mut changes = Vec::new();
    for (index, pair) in items.windows(2).enumerate() {
        let [
            DisplayItem::NodeBoundary {
                node_id,
                entering: true,
            },
            DisplayItem::BeginOpacity { opacity, .. },
        ] = pair
        else {
            continue;
        };
        let style = styles.styles.get(node_id)?;
        if style.opacity != *opacity {
            if !style.has_opacity_group() {
                return None;
            }
            changes.push((*node_id, index + 1, style.opacity));
        }
    }
    Some(changes)
}
