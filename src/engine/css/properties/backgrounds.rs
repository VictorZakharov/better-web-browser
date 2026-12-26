//! Backgrounds, masks and clipping. CSSOM text for the layer lists is in `cssom::backgrounds`.

use super::shorthands::background::{self, apply_longhand, apply_mask, valid_mask};
use super::*;

/// Entries for a mask longhand and its prefixed alias, which differ only in what they copy.
const fn mask(names: &'static [&'static str]) -> Property {
    Property::new(names)
        .apply(|style, v| apply_mask(style, v.name, v.value, v.base_url))
        .accepts(|v| valid_mask(v.name, v.value))
}

const fn layers(names: &'static [&'static str]) -> Property {
    Property::new(names).apply(|style, v| {
        apply_longhand(style, v.name, v.value);
    })
}

pub(super) const PROPERTIES: &[Property] = &[
    Property::new(&["background"])
        .apply(|style, v| apply_background_shorthand(style, v.value, v.base_url))
        .copy(|style, source, _| {
            style.background_color = source.background_color;
            style.background_current_color = source.background_current_color;
            style.background_image.clone_from(&source.background_image);
            style.background_repeat_x = source.background_repeat_x;
            style.background_repeat_y = source.background_repeat_y;
            style.background_position_x = source.background_position_x.clone();
            style.background_position_y = source.background_position_y.clone();
            style.background_size = source.background_size.clone();
            style
                .background_layers
                .clone_from(&source.background_layers);
        })
        .accepts(|v| background::valid(v.value)),
    Property::new(&["background-color"])
        .apply(|style, v| {
            if v.value.eq_ignore_ascii_case("currentcolor") {
                style.background_current_color = true;
                style.background_color = style.color;
            } else if let Some(color) = parse_color(v.value) {
                style.background_current_color = false;
                style.background_color = color;
            }
        })
        .copy(|style, source, _| {
            style.background_color = source.background_color;
            style.background_current_color = source.background_current_color;
        })
        .css_text(|style, _| super::cssom::serialize_color(style.background_color))
        .accepts(|v| v.value == "currentcolor" || parse_color(v.value).is_some()),
    Property::new(&["background-image"])
        .apply(|style, v| {
            let images = images::parse(v.value, v.base_url, false);
            set(&mut style.background_image, images);
        })
        .copy(|style, source, _| style.background_image.clone_from(&source.background_image))
        .css_text(|style, _| style.background_image.css_text())
        .accepts(|v| images::parse(v.value, "", false).is_some()),
    layers(&["background-repeat"])
        .copy(|style, source, _| {
            style.background_repeat_x = source.background_repeat_x;
            style.background_repeat_y = source.background_repeat_y;
            let repeats = &source.background_layers.repeats;
            style.background_layers.repeats.clone_from(repeats);
        })
        .accepts(|v| background::list(v.value, background::repeat).is_some()),
    layers(&["background-position"])
        .copy(|style, source, _| {
            copy_position_x(style, source);
            copy_position_y(style, source);
        })
        .accepts(|v| background::list(v.value, parse_background_position).is_some()),
    layers(&["background-position-x"])
        .copy(|style, source, _| copy_position_x(style, source))
        .accepts(|v| background::list(v.value, |v| parse_background_axis(v, true)).is_some()),
    layers(&["background-position-y"])
        .copy(|style, source, _| copy_position_y(style, source))
        .accepts(|v| background::list(v.value, |v| parse_background_axis(v, false)).is_some()),
    layers(&["background-size"])
        .copy(|style, source, _| {
            style.background_size = source.background_size.clone();
            let sizes = &source.background_layers.sizes;
            style.background_layers.sizes.clone_from(sizes);
        })
        .accepts(|v| background::list(v.value, parse_background_size).is_some()),
    mask(&["mask", "-webkit-mask"]).copy(|style, source, _| {
        style.mask_image.clone_from(&source.mask_image);
        style.mask_layers.clone_from(&source.mask_layers);
        style.mask_composites.clone_from(&source.mask_composites);
    }),
    mask(&["mask-image", "-webkit-mask-image"])
        .copy(|style, source, _| style.mask_image.clone_from(&source.mask_image)),
    mask(&["mask-composite", "-webkit-mask-composite"])
        .copy(|style, source, _| style.mask_composites.clone_from(&source.mask_composites)),
    mask(&["mask-position", "-webkit-mask-position"]).copy(|style, source, _| {
        style.mask_layers.x.clone_from(&source.mask_layers.x);
        style.mask_layers.y.clone_from(&source.mask_layers.y);
    }),
    mask(&["mask-size", "-webkit-mask-size"]).copy(|style, source, _| {
        let sizes = &source.mask_layers.sizes;
        style.mask_layers.sizes.clone_from(sizes);
    }),
    mask(&["mask-repeat", "-webkit-mask-repeat"]).copy(|style, source, _| {
        let repeats = &source.mask_layers.repeats;
        style.mask_layers.repeats.clone_from(repeats);
    }),
    Property::new(&["clip-path"])
        .apply(|style, v| set(&mut style.clip_path, clip_path::ClipPath::parse(v.value)))
        .copy(|style, source, _| style.clip_path.clone_from(&source.clip_path))
        .css_text(|style, _| style.clip_path.clone().serialize(style.font_size))
        .accepts(|v| clip_path::ClipPath::parse(v.value).is_some()),
];

fn copy_position_x(style: &mut ComputedStyle, source: &ComputedStyle) {
    style.background_position_x = source.background_position_x.clone();
    let layers = &source.background_layers.x;
    style.background_layers.x.clone_from(layers);
}

fn copy_position_y(style: &mut ComputedStyle, source: &ComputedStyle) {
    style.background_position_y = source.background_position_y.clone();
    let layers = &source.background_layers.y;
    style.background_layers.y.clone_from(layers);
}
