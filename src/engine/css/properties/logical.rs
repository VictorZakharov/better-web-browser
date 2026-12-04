//! Flow-relative box properties (CSS Logical Properties and Values 1).
//!
//! Breeze lays out only `horizontal-tb`, so the block axis is always vertical (block-start
//! is the top) and `direction` alone picks the physical side of the inline axis. Each
//! logical property is applied by assigning the physical longhands it shares a computed
//! value with, so later physical declarations and CSS-wide keywords cascade as usual.
//! https://drafts.csswg.org/css-logical-1/#box
//!
//! The mapping reads the element's direction as cascaded so far: an inherited `rtl`, or a
//! `direction` declaration that precedes the logical one. A `direction` declared later in
//! the same rule does not re-map an earlier logical declaration.
use super::super::Direction;

/// Physical longhands for a flow-relative property, with the number of values it takes.
pub(in crate::engine::css) struct Mapping {
    pub(in crate::engine::css) sides: [&'static str; 2],
    pub(in crate::engine::css) pair: bool,
}

pub(in crate::engine::css) fn mapping(property: &str, direction: Direction) -> Option<Mapping> {
    if let Some(size) = sizes(property) {
        return Some(Mapping {
            sides: [size, size],
            pair: false,
        });
    }
    let (prefix, axis) = property
        .strip_prefix("margin-")
        .map(|axis| ("margin", axis))
        .or_else(|| {
            property
                .strip_prefix("padding-")
                .map(|axis| ("padding", axis))
        })
        .or_else(|| property.strip_prefix("inset-").map(|axis| ("inset", axis)))?;
    let (start, end) = if direction.is_rtl() {
        ("right", "left")
    } else {
        ("left", "right")
    };
    let side = |physical: &str| -> &'static str { physical_name(prefix, physical) };
    let (sides, pair) = match axis {
        "block" => ([side("top"), side("bottom")], true),
        "inline" => ([side(start), side(end)], true),
        "block-start" => ([side("top"); 2], false),
        "block-end" => ([side("bottom"); 2], false),
        "inline-start" => ([side(start); 2], false),
        "inline-end" => ([side(end); 2], false),
        _ => return None,
    };
    Some(Mapping { sides, pair })
}

/// Splits a one- or two-value logical shorthand into its start and end values.
pub(in crate::engine::css) fn values(value: &str, pair: bool) -> Option<[&str; 2]> {
    if !pair {
        return Some([value; 2]);
    }
    let parts = super::super::borrowed_components(value)?;
    match parts.as_slice() {
        [both] => Some([both; 2]),
        [start, end] => Some([start, end]),
        _ => None,
    }
}

fn sizes(property: &str) -> Option<&'static str> {
    Some(match property {
        "inline-size" => "width",
        "block-size" => "height",
        "min-inline-size" => "min-width",
        "min-block-size" => "min-height",
        "max-inline-size" => "max-width",
        "max-block-size" => "max-height",
        _ => return None,
    })
}

fn physical_name(prefix: &str, side: &str) -> &'static str {
    match (prefix, side) {
        ("margin", "top") => "margin-top",
        ("margin", "right") => "margin-right",
        ("margin", "bottom") => "margin-bottom",
        ("margin", "left") => "margin-left",
        ("padding", "top") => "padding-top",
        ("padding", "right") => "padding-right",
        ("padding", "bottom") => "padding-bottom",
        ("padding", "left") => "padding-left",
        (_, "top") => "top",
        (_, "right") => "right",
        (_, "bottom") => "bottom",
        _ => "left",
    }
}

#[cfg(test)]
mod tests;
