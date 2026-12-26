//! Adjoining vertical margin sets retain positive and negative extrema.
//! https://www.w3.org/TR/CSS22/box.html#collapsing-margins
use super::super::*;
#[cfg(test)]
#[path = "margins/ratio_tests.rs"]
mod ratio_tests;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Default)]
pub(super) struct MarginStrut {
    positive: f32,
    negative: f32,
}

impl From<f32> for MarginStrut {
    fn from(value: f32) -> Self {
        Self::default().with(value)
    }
}

impl MarginStrut {
    pub(super) fn merge(self, other: Self) -> Self {
        self.with(other.positive).with(other.negative)
    }
    pub(super) fn with(self, value: f32) -> Self {
        Self {
            positive: self.positive.max(value),
            negative: self.negative.min(value),
        }
    }
    pub(super) fn size(self) -> f32 {
        self.positive + self.negative
    }
}

#[derive(Clone, Copy, Default)]
pub(in crate::engine::layout) struct MarginProfile {
    pub(super) top: MarginStrut,
    pub(super) bottom: MarginStrut,
    pub(super) through: bool,
    pub(super) absorb_start: bool,
    pub(super) absorb_end: bool,
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(in crate::engine::layout) fn block_establishes_context(&self, node: &NodeRef) -> bool {
        super::floats::establishes_context(self.styles.get(node))
            || !self.styles.get(node).align_content.is_normal()
            || matches!(node.tag_name(), Some("button" | "body" | "html"))
            || Node::composed_parent(node).is_some_and(|parent| {
                matches!(
                    self.styles.get(&parent).display,
                    Display::Flex | Display::InlineFlex | Display::Grid
                )
            })
    }

    pub(super) fn block_margin_profile(&self, node: &NodeRef, width: f32) -> MarginProfile {
        let key = (node.id(), width.to_bits());
        if let Some(profile) = self.margin_profiles.borrow().get(&key) {
            return *profile;
        }
        let profile = self.resolve_block_margin_profile(node, width);
        self.margin_profiles.borrow_mut().insert(key, profile);
        profile
    }

    fn resolve_block_margin_profile(&self, node: &NodeRef, width: f32) -> MarginProfile {
        let style = self.styles.get(node);
        let margins = style.margin.resolve(width, style.font_size);
        let mut profile = MarginProfile {
            top: margins.top.into(),
            bottom: margins.bottom.into(),
            ..Default::default()
        };
        if self.keeps_child_margins(node, style) {
            return profile;
        }
        let padding = style.padding.resolve(width, style.font_size);
        let border = style.border_width.resolve(width, style.font_size);
        let insets = padding.horizontal() + border.horizontal();
        let child_width = (super::sizing::resolve_used_border_box_width(
            style,
            width,
            insets,
            margins,
            (width - margins.horizontal()).max(0.0),
            None,
        ) - insets)
            .max(0.0);
        let mut walk = MarginWalk {
            start_open: padding.top + border.top == 0.0,
            empty: true,
            tail: MarginStrut::default(),
            end_block: false,
        };
        for child in self.block_formatting_children(node) {
            if self.collapses_past(style, &child) {
                continue;
            }
            let child_style = self.styles.get(&child);
            if !is_block_level(child_style.display) || child.element().is_none() {
                walk.inline_content();
            } else {
                let child_profile = self.block_margin_profile(&child, child_width);
                walk.block(&mut profile, child_style.clear, child_profile);
            }
        }
        walk.finish(&mut profile, style, padding, border);
        profile
    }

    /// Whether the margins of the box's children stay inside it: it establishes a context of
    /// its own, or it is not a plain block container.
    fn keeps_child_margins(&self, node: &NodeRef, style: &ComputedStyle) -> bool {
        self.block_establishes_context(node)
            || style.display != Display::Block
            || input_control_data(node).is_some()
            || matches!(
                node.tag_name(),
                Some("img" | "image" | "video" | "svg" | "canvas" | "iframe" | "object")
            )
            || (node.tag_name() == Some("li") && style.list_style_type != ListStyleType::None)
    }

    /// Whether margins collapse across `child` as if it were not there: a box outside the flow,
    /// or collapsible space between blocks.
    fn collapses_past(&self, parent_style: &ComputedStyle, child: &NodeRef) -> bool {
        let style = self.styles.get(child);
        style.display == Display::None
            || style.float != Float::None
            || matches!(style.position, Position::Absolute | Position::Fixed)
            || (child.element().is_none()
                && !parent_style.white_space.preserves_spaces()
                && child.text_content().trim().is_empty())
    }
}

/// What a block's children have contributed so far to the margins that collapse through it.
struct MarginWalk {
    /// Nothing separates the block's top margin from the next child's.
    start_open: bool,
    empty: bool,
    tail: MarginStrut,
    end_block: bool,
}

impl MarginWalk {
    fn inline_content(&mut self) {
        self.start_open = false;
        self.empty = false;
        self.tail = Default::default();
        self.end_block = false;
    }

    fn block(
        &mut self,
        profile: &mut MarginProfile,
        clear: crate::engine::css::Clear,
        child: MarginProfile,
    ) {
        let clears = clear != crate::engine::css::Clear::None;
        if clears {
            self.start_open = false;
            self.empty = false;
        }
        if self.start_open {
            profile.top = profile.top.merge(child.top);
            if child.through {
                profile.top = profile.top.merge(child.bottom);
            }
            profile.absorb_start = true;
        }
        if !child.through {
            self.empty = false;
            self.start_open = false;
            self.tail = child.bottom;
        } else {
            self.tail = self.tail.merge(child.top).merge(child.bottom);
        }
        self.end_block = !clears;
    }

    fn finish(
        self,
        profile: &mut MarginProfile,
        style: &ComputedStyle,
        padding: ResolvedEdges,
        border: ResolvedEdges,
    ) {
        let minimum_zero = matches!(style.min_height, Length::Auto | Length::Px(0.0));
        // CSS Sizing 4 §4.2.1: a ratio-dependent block axis is not treated as
        // computed 'auto' for margin collapsing. Otherwise an empty ratio box
        // paints at its transferred height but advances siblings by zero.
        // Top-child collapse remains permitted; bottom-child/self collapse do not.
        // https://www.w3.org/TR/css-sizing-4/#margin-collapsing
        if style.height == Length::Auto && style.aspect_ratio.preferred(None).is_some() {
            return;
        }
        profile.absorb_end = self.end_block
            && style.height == Length::Auto
            && padding.bottom + border.bottom == 0.0
            && (minimum_zero || !self.empty);
        if profile.absorb_end {
            profile.bottom = profile.bottom.merge(self.tail);
        }
        profile.through = self.empty
            && minimum_zero
            && matches!(style.height, Length::Auto | Length::Px(0.0))
            && padding.vertical() + border.vertical() == 0.0;
    }
}
