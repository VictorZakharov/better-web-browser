//! The children of a flex container: element items, and runs of text that form anonymous items.
use super::super::*;

/// Text between element items, collected into one anonymous item.
#[derive(Default)]
pub(super) struct AnonymousRun {
    atoms: Vec<InlineAtom>,
    pending_space: fragments::PendingSpace,
}

impl AnonymousRun {
    /// Ends the run, and returns its atoms when it has any.
    pub(super) fn take(&mut self) -> Option<Vec<InlineAtom>> {
        if self.atoms.is_empty() {
            return None;
        }
        self.pending_space = None;
        Some(std::mem::take(&mut self.atoms))
    }
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    /// Adds a child that is not an element to `run`. Returns whether `child` was one.
    pub(super) fn collect_flex_text(
        &self,
        child: &NodeRef,
        run: &mut AnonymousRun,
        containing_block: InlineContainingBlock,
    ) -> bool {
        if child.element().is_some() {
            return false;
        }
        if matches!(&child.data, NodeData::Text(text) | NodeData::Cdata(text) if has_rendered_text(&text.borrow()))
        {
            self.collect_inline_root(
                child,
                &mut run.atoms,
                &mut run.pending_space,
                false,
                containing_block,
            );
        }
        true
    }

    /// Whether an element child takes part in flex layout. Positioned children are installed by
    /// layout_block after the flex container's padding-box block size is known.
    pub(super) fn is_flex_item(&self, child: &NodeRef) -> bool {
        let style = self.styles.get(child);
        style.display != Display::None
            && !matches!(style.position, Position::Absolute | Position::Fixed)
    }
}

/// Only document white space (not U+00A0) collapses away between flex items; a run of
/// `&nbsp;` forms an anonymous flex item. https://drafts.csswg.org/css-flexbox-1/#flex-items
pub(in crate::engine::layout) fn has_rendered_text(text: &str) -> bool {
    text.chars()
        .any(|c| !matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}'))
}
