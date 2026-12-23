//! Static position of absolutely positioned children of flex and grid containers.

use super::super::*;
#[cfg(test)]
#[path = "static_position_tests.rs"]
mod tests;

/// Where an absolutely positioned child's margin box starts inside its container's content box
/// while its insets are `auto`.
///
/// Flex containers place it as their sole item, and grid containers as the sole item of an area
/// spanning the content box. Neither stretches it, so it keeps the size it resolved from its
/// containing block. An overflowing child keeps the negative offset of the default alignment.
/// <https://www.w3.org/TR/css-flexbox-1/#abspos-items>
/// <https://www.w3.org/TR/css-grid-1/#static-position>
pub(super) fn aligned_offset(
    container: &ComputedStyle,
    child: &ComputedStyle,
    content: RectF,
    margin_box: (f32, f32),
) -> (f32, f32) {
    let free = (content.width - margin_box.0, content.height - margin_box.1);
    let align = child.align_self.unwrap_or(container.align_items);
    match container.display {
        Display::Grid => {
            let justify = child.justify_self.unwrap_or(container.justify_items);
            (self_offset(justify, free.0), self_offset(align, free.1))
        }
        Display::Flex | Display::InlineFlex => {
            let direction = container.flex_direction;
            let main = |free| content_offset(container.justify_content, direction, free);
            if direction.is_row() {
                (main(free.0), self_offset(align, free.1))
            } else {
                (self_offset(align, free.0), main(free.1))
            }
        }
        _ => (0.0, 0.0),
    }
}

fn self_offset(alignment: AlignItems, free: f32) -> f32 {
    match alignment {
        AlignItems::Stretch | AlignItems::Start => 0.0,
        AlignItems::Center => free / 2.0,
        AlignItems::End => free,
    }
}

/// Distributed alignment falls back for a single item: `space-between` to the start and the
/// others to the center.
fn content_offset(justify: JustifyContent, direction: FlexDirection, free: f32) -> f32 {
    let reverse = direction.is_reverse();
    match justify {
        JustifyContent::Start | JustifyContent::SpaceBetween if !reverse => 0.0,
        JustifyContent::Start | JustifyContent::SpaceBetween => free,
        JustifyContent::End if !reverse => free,
        JustifyContent::End => 0.0,
        JustifyContent::Center | JustifyContent::SpaceAround | JustifyContent::SpaceEvenly => {
            free / 2.0
        }
    }
}
