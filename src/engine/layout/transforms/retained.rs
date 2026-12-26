//! Move an existing transform group without laying its page out again.
//!
//! A transform changes no other box: only the group's matrix, the ink bounds recorded for it,
//! and where its own boxes are seen. Anything less certain takes normal layout.
//! https://www.w3.org/TR/css-transforms-1/#transform-rendering
use super::*;
use crate::engine::{Page, invalidation::RenderInvalidation};
use engine::box_tree::BoxTree;

#[cfg(test)]
mod tests;

struct Moved {
    node: NodeRef,
    /// The group's `BeginTransform` and its `EndTransform`.
    items: [usize; 2],
    transform: UsedTransform,
    /// From where the group's content was seen to where it is seen now.
    delta: Affine2D,
}

impl LayoutOutput {
    /// The caller must exclude pending resources, viewport changes and frame layout.
    /// Validates every change before it alters any retained geometry.
    pub(crate) fn try_refresh_transforms(
        &mut self,
        page: &Page,
        viewport: [f32; 3],
        invalidation: &RenderInvalidation,
        stats: &crate::engine::StyleRefreshStats,
    ) -> bool {
        if !stats.transform_only
            || stats.changed_styles == 0
            || stats.full_rebuild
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
        let Some(tree) = BoxTree::current(
            styles,
            &page.layout_box_tree,
            &page.wanted_contents.borrow(),
        ) else {
            return false;
        };
        let refreshed = self.move_groups(&tree, stats.changed_transforms);
        tree.retain();
        refreshed
    }

    fn move_groups(&mut self, styles: &BoxTree<'_>, changed: usize) -> bool {
        let Some(moved) = self.moved_groups(styles) else {
            return false;
        };
        // Inline, fixed and generated boxes, and those that had no group before, are not found.
        if moved.len() != changed {
            return false;
        }
        let Some(ports) = moved
            .iter()
            .map(|group| self.reaching_port(styles, group))
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        for group in moved {
            let [begin, end] = group.items;
            let Some(ink) = opacity::range_bounds(&self.items[begin + 1..end]) else {
                continue;
            };
            let ink = group.transform.matrix.bounds(ink);
            if let DisplayItem::EndTransform { bounds } = &mut self.items[end] {
                *bounds = ink;
            }
            if let DisplayItem::BeginTransform {
                bounds,
                matrix,
                motion,
            } = &mut self.items[begin]
            {
                *bounds = ink;
                *matrix = group.transform.matrix;
                *motion = group.transform.motion;
            }
            self.transform_boxes(styles, &group.node, group.delta);
        }
        for port in ports.into_iter().flatten() {
            let Some(rect) = self.scroll_boxes.get(&port.id()).map(|scroll| scroll.port) else {
                continue;
            };
            let (right, bottom) = self.scroll_reach(styles, &port, rect);
            if let Some(scroll) = self.scroll_boxes.get_mut(&port.id()) {
                scroll.content_width = right - rect.x;
                scroll.content_height = bottom - rect.y;
            }
        }
        true
    }

    /// Transforms count toward scrollable overflow. Returns the box whose scrollport reaches the
    /// moved group, or `Some(None)` for a group within the document's extent before and after.
    /// `None` when the move could show or hide a scrollbar, or scroll something.
    /// https://drafts.csswg.org/css-overflow-3/#scrollable
    fn reaching_port(&self, styles: &BoxTree<'_>, group: &Moved) -> Option<Option<NodeRef>> {
        let clipping =
            std::iter::successors(styles.parent(&group.node), |node| styles.parent(node))
                .take_while(|node| node.element().is_some())
                .find(|node| {
                    !matches!(node.tag_name(), Some("html" | "body"))
                        && styles.get(node).overflow_hidden
                });
        if let Some(port) = clipping {
            let scroll = self.scroll_boxes.get(&port.id())?;
            // A transformed port no longer shares the boxes' coordinates.
            let fixed = !scroll.user_x
                && !scroll.user_y
                && (scroll.offset_x, scroll.offset_y) == (0.0, 0.0)
                && scroll.clip_y
                && self.fragments.layout_rect(port.id()).is_none();
            return fixed.then_some(Some(port));
        }
        styles
            .descendants(&group.node)
            .iter()
            .filter_map(|node| self.node_bounds.get(&node.id()))
            .all(|rect| {
                rect.bottom() < self.content_height
                    && group.delta.bounds(*rect).bottom() <= self.content_height
            })
            .then_some(None)
    }

    /// The groups whose element now has another transform, or `None` when one of them cannot be
    /// moved on its own.
    fn moved_groups(&self, styles: &BoxTree<'_>) -> Option<Vec<Moved>> {
        let mut moved = Vec::new();
        // Groups that record ink bounds of what they enclose, by the item that opened them.
        let mut enclosing = Vec::new();
        for (index, item) in self.items.iter().enumerate() {
            match item {
                DisplayItem::EndTransform { .. }
                | DisplayItem::EndOpacity { .. }
                | DisplayItem::EndMask { .. } => {
                    enclosing.pop();
                }
                DisplayItem::BeginTransform { matrix, motion, .. } => {
                    if let Some(node) = self.transform_owner(styles, index) {
                        let used = self.used_transform(
                            &node,
                            styles.get(&node),
                            *matrix,
                            motion.as_deref(),
                        )?;
                        if (used.matrix, &used.motion) != (*matrix, motion) {
                            if !enclosing.is_empty() || is_viewport_positioned(styles, &node) {
                                return None;
                            }
                            moved.push(Moved {
                                delta: used.matrix.then_local(matrix.inverse()?),
                                node,
                                items: [index, self.frameless_group_end(index)?],
                                transform: used,
                            });
                        }
                    }
                    enclosing.push(index);
                }
                DisplayItem::BeginOpacity { .. }
                | DisplayItem::BeginMask { .. }
                | DisplayItem::BeginCssMask { .. } => enclosing.push(index),
                _ => {}
            }
        }
        Some(moved)
    }

    /// The element whose boundary opens right before the group at `index`.
    fn transform_owner(&self, styles: &BoxTree<'_>, index: usize) -> Option<NodeRef> {
        match self.items.get(index.checked_sub(1)?)? {
            DisplayItem::NodeBoundary {
                node_id,
                entering: true,
            } => styles.node(*node_id),
            _ => None,
        }
    }

    /// The end of the group, or `None` when it shows a nested document.
    fn frameless_group_end(&self, begin: usize) -> Option<usize> {
        let end = self.group_end(begin)?;
        let embeds = |item: &DisplayItem| matches!(item, DisplayItem::EmbeddedFrame { .. });
        (!self.items[begin..end].iter().any(embeds)).then_some(end)
    }

    fn group_end(&self, begin: usize) -> Option<usize> {
        let mut depth = 0_usize;
        for (offset, item) in self.items[begin..].iter().enumerate() {
            match item {
                DisplayItem::BeginTransform { .. } => depth += 1,
                DisplayItem::EndTransform { .. } => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(begin + offset);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// `style`'s transform about the origin of the group it replaces. Ancestors may have moved
    /// that group since it was made, so the origin comes from the group and not from the box.
    fn used_transform(
        &self,
        node: &NodeRef,
        style: &ComputedStyle,
        previous: Affine2D,
        motion: Option<&TransformMotion>,
    ) -> Option<UsedTransform> {
        let size = self.fragments.layout_rect(node.id()).or_else(|| {
            // An identity transform leaves the box where layout put it.
            (previous == Affine2D::IDENTITY)
                .then(|| self.node_bounds.get(&node.id()).copied())
                .flatten()
        })?;
        if style.transform_box.uses_content() {
            return None;
        }
        let origin = match motion {
            Some(motion) => motion.origin,
            // A translation is the same about any origin.
            None if previous.translation().is_some() => [0.0; 2],
            None => return None,
        };
        let used = style.transform_about(origin, size.width, size.height);
        (used.is_group() && (motion.is_some() || used.matrix.translation().is_some()))
            .then_some(used)
    }

    pub(super) fn transform_boxes(
        &mut self,
        styles: &BoxTree<'_>,
        node: &NodeRef,
        matrix: Affine2D,
    ) {
        let fragments = std::sync::Arc::make_mut(&mut self.fragments);
        for descendant in styles.descendants(node) {
            let id = descendant.id();
            if let Some(rect) = self.node_bounds.get_mut(&id) {
                fragments.retain_layout_rect(id, *rect);
                *rect = self.transformed.boxes.apply(id, *rect, matrix);
            }
            if let Some(clip) = self.clip_paths.get_mut(&id) {
                *clip = self.transformed.clips.apply(id, *clip, matrix);
            }
            if let Some(scroll) = self.scroll_boxes.get_mut(&id) {
                // Scrolling extents, clamping and client sizes remain layout-space
                // values; only the hit-test clip gets the visual transformation.
                self.transformed.ports.apply(id, scroll.port, matrix);
            }
            fragments.transform(id, matrix);
        }
    }
}

/// Fixed and sticky boxes have paint and geometry of their own beside the display list.
fn is_viewport_positioned(styles: &BoxTree<'_>, node: &NodeRef) -> bool {
    std::iter::successors(Some(node.clone()), Node::composed_parent).any(|node| {
        node.element().is_some()
            && matches!(
                styles.get(&node).position,
                Position::Fixed | Position::Sticky
            )
    })
}
