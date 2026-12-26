//! Border-box positions of in-flow, floating, relative, absolute and fixed blocks.

use super::super::*;
use super::frame::BlockFrame;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(super) fn resolve_block_position(
        &self,
        frame: &BlockFrame<'_>,
        border_box_width: f32,
    ) -> (f32, f32) {
        let in_flow = (
            in_flow_x(frame, border_box_width),
            frame.space.y + frame.margins.top,
        );
        match frame.style.position {
            Position::Absolute | Position::Fixed => {
                self.absolute_position(frame, border_box_width, in_flow)
            }
            Position::Relative => self.relative_position(frame, in_flow),
            _ => in_flow,
        }
    }

    fn absolute_position(
        &self,
        frame: &BlockFrame<'_>,
        border_box_width: f32,
        (mut x, mut y): (f32, f32),
    ) -> (f32, f32) {
        let BlockFrame {
            style,
            space,
            margins,
            ..
        } = *frame;
        let positioning = if style.position == Position::Fixed {
            self.viewport.rect()
        } else {
            RectF {
                x: space.x,
                y: space.y,
                width: space.width,
                height: space.height.unwrap_or_else(|| self.viewport.height()),
            }
        };
        let left = style.left.resolve(positioning.width, style.font_size);
        let right = style.right.resolve(positioning.width, style.font_size);
        if let Some(left) = left {
            x = positioning.x + left + margins.left;
            if right.is_some() && centers_in(style, border_box_width, positioning.width) {
                x = positioning.x + (positioning.width - border_box_width) / 2.0;
            }
        } else if let Some(right) = right {
            x = positioning.x + positioning.width - border_box_width - right - margins.right;
        }
        if let Some(top) = style.top.resolve(positioning.height, style.font_size) {
            y = positioning.y + top + margins.top;
        } else if let Some(bottom) = style.bottom.resolve(positioning.height, style.font_size) {
            y = positioning.y + positioning.height - bottom;
        }
        (x, y)
    }

    fn relative_position(&self, frame: &BlockFrame<'_>, (mut x, mut y): (f32, f32)) -> (f32, f32) {
        let BlockFrame { style, space, .. } = *frame;
        if let Some(left) = style.left.resolve(space.width, style.font_size) {
            x += left;
        } else if let Some(right) = style.right.resolve(space.width, style.font_size) {
            x -= right;
        }
        if let Some(top) = self
            .viewport
            .resolve_against_height(&style.top, style.font_size)
        {
            y += top;
        } else if let Some(bottom) = self
            .viewport
            .resolve_against_height(&style.bottom, style.font_size)
        {
            y -= bottom;
        }
        (x, y)
    }
}

fn in_flow_x(frame: &BlockFrame<'_>, border_box_width: f32) -> f32 {
    let BlockFrame {
        style,
        space,
        margins,
        ..
    } = *frame;
    if centers_in(style, border_box_width, space.width) {
        space.x + (space.width - border_box_width) / 2.0
    } else if style.float == Float::Right || style.margin.left == Length::Auto {
        space.x + space.width - border_box_width - margins.right
    } else {
        space.x + margins.left
    }
}

/// Whether automatic margins on both sides share the space left in a container.
fn centers_in(style: &ComputedStyle, border_box_width: f32, containing_width: f32) -> bool {
    style.margin.left == Length::Auto
        && style.margin.right == Length::Auto
        && border_box_width < containing_width
}
