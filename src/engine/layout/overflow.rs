//! Overflow clip boundaries for retained descendant painting.

use super::*;
use crate::engine::css::Overflow;

#[cfg(test)]
#[path = "tests_overflow.rs"]
mod tests;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(super) fn begin_overflow_clip(
        &mut self,
        node: &NodeRef,
        style: &ComputedStyle,
    ) -> Option<usize> {
        // The root's overflow is applied to the viewport. Its horizontal clip
        // must not become a fixed-height element clip as the viewport scrolls.
        let viewport_root = node.tag_name() == Some("html")
            && matches!(style.overflow_axes().1, Overflow::Auto | Overflow::Scroll);
        (self.emit_paint
            && style.overflow_hidden
            && !viewport_root
            && !self.propagates_body_overflow(node))
        .then(|| {
            let index = self.output.items.len();
            self.output.items.push(DisplayItem::BeginClip {
                bounds: RectF::default(),
            });
            index
        })
    }

    /// Whether this box is closed and nothing inside its clip is painted. Its contents are laid
    /// out like any others, for script and assistive technology ask where they are.
    ///
    /// A positioned box of one pixel is the usual way to keep text for screen readers only. The
    /// deprecated `clip` property that goes with it hides that pixel too; it is not implemented,
    /// so the pixel is left out here.
    fn hides_contents(&self, node: &NodeRef, style: &ComputedStyle, bounds: RectF) -> bool {
        let closed = bounds.height <= 0.0;
        let pixel = matches!(style.position, Position::Absolute | Position::Fixed)
            && bounds.width <= 1.0
            && bounds.height <= 1.0;
        // A box fixed to the viewport is not clipped by the boxes around it.
        (closed || pixel)
            && self
                .styles
                .descendants(node)
                .iter()
                .all(|inner| self.styles.get(inner).position != Position::Fixed)
    }

    /// A visible root passes the body's overflow to the viewport, and the body
    /// itself then clips nothing. Pages of absolutely positioned content often
    /// have a body without height.
    /// <https://drafts.csswg.org/css-overflow-3/#overflow-propagation>
    fn propagates_body_overflow(&self, node: &NodeRef) -> bool {
        node.tag_name() == Some("body")
            && node.parent().is_some_and(|root| {
                root.tag_name() == Some("html")
                    && self.styles.get(&root).overflow_axes()
                        == (Overflow::Visible, Overflow::Visible)
            })
    }

    pub(super) fn finish_overflow_clip(
        &mut self,
        node: &NodeRef,
        style: &ComputedStyle,
        index: Option<usize>,
        bounds: RectF,
    ) {
        let Some(index) = index else {
            return;
        };
        let DisplayItem::BeginClip {
            bounds: begin_bounds,
        } = &mut self.output.items[index]
        else {
            return;
        };
        *begin_bounds = bounds;
        if self.hides_contents(node, style, bounds) {
            self.output.items.truncate(index + 1);
        }
        self.output.items.push(DisplayItem::EndClip { bounds });
    }
}
