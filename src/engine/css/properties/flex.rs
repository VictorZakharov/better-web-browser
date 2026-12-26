//! Flex item and container longhands with their prefixed aliases and shorthands.
use super::values::scalars::NumberValue;
use super::*;

fn is_factor(candidate: &Candidate<'_>) -> bool {
    NumberValue::nonnegative(candidate.value).is_some()
}

pub(super) const PROPERTIES: &[Property] = &[
    Property::new(&[
        "flex-direction",
        "-webkit-flex-direction",
        "-moz-flex-direction",
    ])
    .apply(|style, v| set(&mut style.flex_direction, parse_flex_direction(v.value)))
    .copy(|style, source, _| style.flex_direction = source.flex_direction)
    .css_text(|style, _| {
        match style.flex_direction {
            FlexDirection::Row => "row",
            FlexDirection::RowReverse => "row-reverse",
            FlexDirection::Column => "column",
            FlexDirection::ColumnReverse => "column-reverse",
        }
        .to_string()
    })
    .accepts(|v| parse_flex_direction(v.value).is_some()),
    Property::new(&["flex-wrap", "-webkit-flex-wrap", "-moz-flex-wrap"])
        .apply(|style, v| {
            if matches!(v.value, "nowrap" | "wrap" | "wrap-reverse") {
                style.flex_wrap = v.value != "nowrap";
            }
        })
        .copy(|style, source, _| style.flex_wrap = source.flex_wrap)
        .css_text(|style, _| if style.flex_wrap { "wrap" } else { "nowrap" }.to_string())
        .accepts(|v| matches!(v.value, "nowrap" | "wrap")),
    Property::new(&["flex-flow", "-webkit-flex-flow", "-moz-flex-flow"])
        .apply(|style, v| assign_flex_flow(style, v.value))
        .copy(|style, source, _| {
            style.flex_direction = source.flex_direction;
            style.flex_wrap = source.flex_wrap;
        })
        .accepts(|v| is_flex_flow(v.value)),
    Property::new(&[
        "flex-grow",
        "-webkit-flex-grow",
        "-moz-flex-grow",
        "-webkit-box-flex",
    ])
    .apply(|style, v| {
        if let Some(grow) = NumberValue::nonnegative(v.value) {
            grow.assign(&mut style.flex_grow, &mut style.scalar_calculations.grow);
        }
    })
    .copy(|style, source, _| copy_grow(style, source))
    .css_text(|style, _| super::cssom::serialize_number(style.flex_grow))
    .accepts(is_factor),
    Property::new(&["flex-shrink", "-webkit-flex-shrink", "-moz-flex-shrink"])
        .apply(|style, v| {
            if let Some(shrink) = NumberValue::nonnegative(v.value) {
                let pending = &mut style.scalar_calculations.shrink;
                shrink.assign(&mut style.flex_shrink, pending);
            }
        })
        .copy(|style, source, _| copy_shrink(style, source))
        .css_text(|style, _| super::cssom::serialize_number(style.flex_shrink))
        .accepts(is_factor),
    Property::new(&["flex-basis", "-webkit-flex-basis", "-moz-flex-basis"])
        .apply(|style, v| set(&mut style.flex_basis, shorthands::flex::basis(v.value)))
        .copy(|style, source, _| style.flex_basis = source.flex_basis.clone())
        .accepts(|v| shorthands::flex::basis(v.value).is_some()),
    Property::new(&["flex", "-webkit-flex", "-moz-flex"])
        .apply(|style, v| assign_flex(style, v.value))
        .copy(|style, source, _| {
            copy_grow(style, source);
            copy_shrink(style, source);
            style.flex_basis = source.flex_basis.clone();
        })
        .accepts(|v| shorthands::flex::parse(v.value).is_some()),
];

fn copy_grow(style: &mut ComputedStyle, source: &ComputedStyle) {
    style.flex_grow = source.flex_grow;
    let pending = &source.scalar_calculations.grow;
    style.scalar_calculations.grow.clone_from(pending);
}

fn copy_shrink(style: &mut ComputedStyle, source: &ComputedStyle) {
    style.flex_shrink = source.flex_shrink;
    let pending = &source.scalar_calculations.shrink;
    style.scalar_calculations.shrink.clone_from(pending);
}

fn is_flex_flow(value: &str) -> bool {
    let mut direction = false;
    let mut wrap = false;
    let mut count = 0;
    for token in value.split_ascii_whitespace() {
        count += 1;
        match token {
            "row" | "row-reverse" | "column" | "column-reverse" if !direction => direction = true,
            "nowrap" | "wrap" if !wrap => wrap = true,
            _ => return false,
        }
    }
    (1..=2).contains(&count)
}
