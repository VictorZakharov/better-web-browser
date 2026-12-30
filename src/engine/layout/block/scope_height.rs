//! The height of the padding box that nested absolutely positioned boxes resolve against.
//
// A box inside a static child of a positioned block is laid out with that child, before the
// block's automatic height is known. It first sees a guess: the block's specified height, or the
// height the block itself was offered. When such a box depends on the height and the guess was
// wrong, the block is laid out once more with the height it turned out to have. In-flow contents
// do not depend on it, so the second height is the same. Heights are remembered for the pass, so
// positioned blocks nested in each other do not double the work at every level.
// https://www.w3.org/TR/CSS22/visudet.html#containing-block-details

use super::super::*;
use super::positioned::establishes_containing_block;
#[cfg(test)]
#[path = "scope_height_tests.rs"]
mod tests;

/// Whether where an absolutely positioned box goes, or its size, depends on how tall its
/// containing block is.
pub(super) fn depends_on_containing_height(style: &ComputedStyle) -> bool {
    style.position == Position::Absolute
        && (style.bottom != Length::Auto
            || [
                &style.top,
                &style.height,
                &style.min_height,
                &style.max_height,
            ]
            .iter()
            .any(|length| length.has_percentage()))
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    /// Lays out `node`, and again when boxes nested in it were placed against a wrong height.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine::layout) fn layout_block_in_scope(
        &mut self,
        node: &NodeRef,
        x: f32,
        y: f32,
        width: f32,
        height: Option<f32>,
        used_width: Option<UsedInlineSize>,
        used_height: Option<f32>,
    ) -> BlockMetrics {
        // A measuring layout keeps only the block's size, which these boxes do not change.
        let measures = !self.emit_paint && !self.retain_fragments;
        if measures || !establishes_containing_block(self.styles.get(node)) {
            return self.layout_block_attempt(node, x, y, width, height, used_width, used_height);
        }
        let before = self.layout_checkpoint();
        let guess = self.scope_heights.get(&node.id()).copied();
        let result = self.layout_block_attempt(node, x, y, width, height, used_width, used_height);
        if self.scope_heights.get(&node.id()).copied() == guess {
            return result;
        }
        self.roll_back_layout(node, &before);
        self.layout_block_attempt(node, x, y, width, height, used_width, used_height)
    }

    /// Remembers the height of `node`'s padding box if a nested box used another one.
    pub(super) fn settle_scope_height(
        &mut self,
        node: &NodeRef,
        style: &ComputedStyle,
        height: f32,
    ) {
        if establishes_containing_block(style)
            && let Some(used) = self.absolute_scope.used_height()
            && (used - height).abs() > 0.01
        {
            self.scope_heights.insert(node.id(), height);
        }
    }
}
