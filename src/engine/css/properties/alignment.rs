//! Box Alignment item and self keywords with their `place-*` shorthands.
//! https://drafts.csswg.org/css-align-3/#place-items-property
use super::*;

pub(super) fn apply(style: &mut ComputedStyle, name: &str, value: &str) -> bool {
    match name {
        "align-items" | "-webkit-align-items" | "-webkit-box-align" => {
            style.align_items_center = value == "center";
            style.align_items = match value {
                "center" => AlignItems::Center,
                "end" | "flex-end" => AlignItems::End,
                "start" | "flex-start" => AlignItems::Start,
                _ => AlignItems::Stretch,
            };
        }
        "justify-items" => {
            if let Some(alignment) = inline_alignment(value) {
                style.justify_items = alignment;
            }
        }
        // `auto` defers to the grid container's `justify-items` at layout time.
        "justify-self" => {
            style.justify_self = match value {
                "auto" => None,
                value => match inline_alignment(value) {
                    Some(alignment) => Some(alignment),
                    None => return true,
                },
            };
        }
        "place-items" | "place-self" => {
            let mut parts = value.split_ascii_whitespace();
            let (Some(block), inline, None) = (parts.next(), parts.next(), parts.next()) else {
                return true;
            };
            let (align, justify) = if name == "place-items" {
                ("align-items", "justify-items")
            } else {
                ("align-self", "justify-self")
            };
            if !super::flex::apply(style, align, block) {
                apply(style, align, block);
            }
            apply(style, justify, inline.unwrap_or(block));
        }
        _ => return false,
    }
    true
}

pub(in crate::engine::css) fn inline_alignment(value: &str) -> Option<AlignItems> {
    Some(match value {
        "normal" | "stretch" => AlignItems::Stretch,
        "center" => AlignItems::Center,
        "start" | "flex-start" | "self-start" | "left" => AlignItems::Start,
        "end" | "flex-end" | "self-end" | "right" => AlignItems::End,
        _ => return None,
    })
}
