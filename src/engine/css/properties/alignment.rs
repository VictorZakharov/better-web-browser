//! Box Alignment content, item and self keywords with their `place-*` shorthands.
//! https://drafts.csswg.org/css-align-3/#place-items-property
use super::*;

pub(super) const PROPERTIES: &[Property] = &[
    Property::new(&["align-content"])
        .apply(|style, v| set(&mut style.align_content, ContentAlignment::parse(v.value)))
        .copy(|style, source, _| style.align_content = source.align_content)
        .css_text(|style, _| style.align_content.css_text())
        .accepts(|v| ContentAlignment::parse(v.value).is_some()),
    Property::new(&[
        "justify-content",
        "-webkit-justify-content",
        "-webkit-box-pack",
    ])
    .apply(|style, v| {
        style.justify_content_end = matches!(v.value, "end" | "flex-end" | "right");
        style.justify_content = match v.value {
            "end" | "flex-end" | "right" => JustifyContent::End,
            "center" => JustifyContent::Center,
            "space-between" | "justify" => JustifyContent::SpaceBetween,
            "space-around" => JustifyContent::SpaceAround,
            "space-evenly" => JustifyContent::SpaceEvenly,
            _ => JustifyContent::Start,
        };
    })
    .copy(|style, source, _| {
        style.justify_content_end = source.justify_content_end;
        style.justify_content = source.justify_content;
    })
    .accepts(|v| {
        matches!(
            v.value,
            "start"
                | "flex-start"
                | "left"
                | "end"
                | "flex-end"
                | "right"
                | "center"
                | "space-between"
                | "space-around"
                | "space-evenly"
                | "justify"
        )
    }),
    Property::new(&["align-items", "-webkit-align-items", "-webkit-box-align"])
        .apply(|style, v| assign_align_items(style, v.value))
        .copy(|style, source, _| {
            style.align_items_center = source.align_items_center;
            style.align_items = source.align_items;
        })
        .accepts(|v| is_align_items(v.value)),
    Property::new(&["align-self"])
        .apply(|style, v| set(&mut style.align_self, parse_align_self(v.value)))
        .copy(|style, source, _| style.align_self = source.align_self)
        .css_text(|style, _| {
            match style.align_self {
                None => "auto",
                Some(AlignItems::Stretch) => "stretch",
                Some(AlignItems::Start) => "start",
                Some(AlignItems::End) => "end",
                Some(AlignItems::Center) => "center",
            }
            .into()
        })
        .accepts(|v| parse_align_self(v.value).is_some()),
    Property::new(&["justify-items"])
        .apply(|style, v| set(&mut style.justify_items, inline_alignment(v.value)))
        .copy(|style, source, _| style.justify_items = source.justify_items)
        .accepts(|v| inline_alignment(v.value).is_some()),
    // `auto` defers to the grid container's `justify-items` at layout time.
    Property::new(&["justify-self"])
        .apply(|style, v| set(&mut style.justify_self, parse_justify_self(v.value)))
        .copy(|style, source, _| style.justify_self = source.justify_self)
        .accepts(|v| parse_justify_self(v.value).is_some()),
    Property::new(&["place-items"])
        .apply(|style, v| {
            if let Some((block, inline)) = place_parts(v.value) {
                assign_align_items(style, block);
                set(&mut style.justify_items, inline_alignment(inline));
            }
        })
        .accepts(|v| accepts_place(v, "align-items", "justify-items")),
    Property::new(&["place-self"])
        .apply(|style, v| {
            if let Some((block, inline)) = place_parts(v.value) {
                set(&mut style.align_self, parse_align_self(block));
                set(&mut style.justify_self, parse_justify_self(inline));
            }
        })
        .accepts(|v| accepts_place(v, "align-self", "justify-self")),
];

fn assign_align_items(style: &mut ComputedStyle, value: &str) {
    style.align_items_center = value == "center";
    style.align_items = match value {
        "center" => AlignItems::Center,
        "end" | "flex-end" => AlignItems::End,
        "start" | "flex-start" => AlignItems::Start,
        _ => AlignItems::Stretch,
    };
}

fn is_align_items(value: &str) -> bool {
    matches!(
        value,
        "stretch" | "start" | "flex-start" | "end" | "flex-end" | "center"
    )
}

/// The computed value: `auto` is `None`, and defers to the container.
fn parse_align_self(value: &str) -> Option<Option<AlignItems>> {
    Some(match value {
        "auto" => None,
        "normal" | "stretch" => Some(AlignItems::Stretch),
        "start" | "flex-start" => Some(AlignItems::Start),
        "end" | "flex-end" => Some(AlignItems::End),
        "center" => Some(AlignItems::Center),
        _ => return None,
    })
}

fn parse_justify_self(value: &str) -> Option<Option<AlignItems>> {
    if value == "auto" {
        return Some(None);
    }
    inline_alignment(value).map(Some)
}

/// The block and inline halves of a `place-*` value; one keyword sets both.
fn place_parts(value: &str) -> Option<(&str, &str)> {
    let mut parts = value.split_ascii_whitespace();
    let block = parts.next()?;
    let inline = parts.next().unwrap_or(block);
    parts.next().is_none().then_some((block, inline))
}

fn accepts_place(candidate: &Candidate<'_>, block_name: &str, inline_name: &str) -> bool {
    place_parts(candidate.value).is_some_and(|(block, inline)| {
        supports::declaration(block_name, block, candidate.keep_incomplete)
            && supports::declaration(inline_name, inline, candidate.keep_incomplete)
    })
}

fn inline_alignment(value: &str) -> Option<AlignItems> {
    Some(match value {
        "normal" | "stretch" => AlignItems::Stretch,
        "center" => AlignItems::Center,
        "start" | "flex-start" | "self-start" | "left" => AlignItems::Start,
        "end" | "flex-end" | "self-end" | "right" => AlignItems::End,
        _ => return None,
    })
}
