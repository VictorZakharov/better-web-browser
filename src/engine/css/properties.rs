//! Property application. Every property is an entry in [`table`], grouped in one file per family.

use super::*;
mod alignment;
mod backgrounds;
mod borders;
mod boxes;
mod flex;
mod grid;
mod helpers;
pub(super) mod logical;
mod paint;
mod table;
pub(super) mod table_spacing;
mod text;
mod timing;
use helpers::*;
pub(super) use table::{Candidate, Property, property};
use table::{Declared, set};

pub(super) fn apply_declaration(
    style: &mut ComputedStyle,
    (name, value): (&str, &str),
    context: DeclarationContext<'_>,
) {
    let value = value.trim();
    if let Some(mapping) = logical::mapping(name, style.direction) {
        apply_logical(style, mapping, value, context);
        return;
    }
    let property = property(name);
    if super::css_wide::apply_css_wide_keyword(style, name, property, value, &context) {
        return;
    }
    let Some(property) = property else {
        return;
    };
    let declared = Declared {
        name,
        value,
        parent: context.parent,
        base_url: context.base_url,
        viewport_width: context.viewport_width,
        viewport_height: context.viewport_height,
    };
    property.apply_value(style, &declared);
}

fn apply_logical(
    style: &mut ComputedStyle,
    mapping: logical::Mapping,
    value: &str,
    context: DeclarationContext<'_>,
) {
    let Some(values) = logical::values(value, mapping.pair) else {
        return;
    };
    let count = if mapping.pair { 2 } else { 1 };
    for (side, value) in mapping.sides.into_iter().zip(values).take(count) {
        apply_declaration(style, (side, value), context);
    }
}
