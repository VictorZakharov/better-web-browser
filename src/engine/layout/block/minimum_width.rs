//! `min-width`, including the sizes that depend on a box's contents.
//! https://drafts.csswg.org/css-sizing-3/#valdef-width-max-content

use super::*;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    /// The border-box width that `min-width` asks for; `None` for `auto`.
    pub(in crate::engine::layout) fn outer_minimum_width(
        &mut self,
        node: &NodeRef,
        style: &ComputedStyle,
        basis: f32,
        insets: f32,
    ) -> Option<f32> {
        self.content_minimum_width(node, style, insets).or_else(|| {
            resolve_outer_size(
                style.min_width.clone(),
                basis,
                style.font_size,
                insets,
                style.box_sizing,
            )
        })
    }

    /// The border-box width for `min-content` and `max-content`; `None` for every other value.
    pub(in crate::engine::layout) fn content_minimum_width(
        &mut self,
        node: &NodeRef,
        style: &ComputedStyle,
        insets: f32,
    ) -> Option<f32> {
        let widest = match style.min_width {
            Length::MinContent => false,
            Length::MaxContent => true,
            _ => return None,
        };
        let flex = matches!(style.display, Display::Flex | Display::InlineFlex);
        let content = if let Some(width) = self.natural_content_width(node, style, None) {
            width
        } else if flex && widest {
            self.flex_container_intrinsic_width(node, style, None)
        } else if flex {
            self.flex_container_min_content_width(node, style, None)
        } else {
            let (narrowest, preferred) = self.intrinsic_content_widths(node, None);
            if widest { preferred } else { narrowest }
        };
        Some(content + insets)
    }
}
