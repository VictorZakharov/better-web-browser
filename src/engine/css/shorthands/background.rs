//! Atomic layer parsing: a malformed layer cannot reset earlier declarations.
use super::*;
use crate::engine::css::values::mask_composite::MaskComposite;

pub(in crate::engine::css) fn list<T>(
    value: &str,
    parse: impl Fn(&str) -> Option<T>,
) -> Option<Vec<T>> {
    if value.len() > 16_384 {
        return None;
    }
    let parts = split_css_top_level(value, ',').collect::<Vec<_>>();
    if parts.is_empty() || parts.len() > 32 {
        return None;
    }
    parts.into_iter().map(|value| parse(value.trim())).collect()
}

pub(in crate::engine::css) fn repeat(value: &str) -> Option<(bool, bool)> {
    let parts = borrowed_components(value)?;
    match parts.as_slice() {
        ["repeat-x"] => Some((true, false)),
        ["repeat-y"] => Some((false, true)),
        [a] => ordinary_repeat(a).map(|repeat| (repeat, repeat)),
        [a, b] => Some((ordinary_repeat(a)?, ordinary_repeat(b)?)),
        _ => None,
    }
}

fn ordinary_repeat(value: &str) -> Option<bool> {
    match value {
        "repeat" => Some(true),
        "no-repeat" => Some(false),
        _ => None,
    }
}

pub(in crate::engine::css) fn position(value: &str) -> Option<(Length, Length)> {
    let center = Length::Percent(50.0);
    match borrowed_components(value)?.as_slice() {
        [a] if is_vertical(a) => Some((center, position_keyword(a)?)),
        [a] => Some((position_offset(a)?, center)),
        [a, b] if is_vertical(a) || is_horizontal(b) => vertical_first(a, b),
        [a, b] => Some((position_offset(a)?, position_offset(b)?)),
        _ => None,
    }
}

/// Only keywords can be in the vertical, horizontal order.
fn vertical_first(vertical: &str, horizontal: &str) -> Option<(Length, Length)> {
    let ordered = (is_vertical(vertical) || vertical == "center")
        && (is_horizontal(horizontal) || horizontal == "center");
    ordered.then_some((position_keyword(horizontal)?, position_keyword(vertical)?))
}

fn is_horizontal(value: &str) -> bool {
    matches!(value, "left" | "right")
}

fn is_vertical(value: &str) -> bool {
    matches!(value, "top" | "bottom")
}

fn position_keyword(value: &str) -> Option<Length> {
    match value {
        "left" | "top" => Some(Length::Percent(0.0)),
        "center" => Some(Length::Percent(50.0)),
        "right" | "bottom" => Some(Length::Percent(100.0)),
        _ => None,
    }
}

fn position_offset(value: &str) -> Option<Length> {
    position_keyword(value).or_else(|| parse_length(value).filter(|v| *v != Length::Auto))
}

pub(in crate::engine::css) fn apply_longhand(
    style: &mut ComputedStyle,
    name: &str,
    value: &str,
) -> bool {
    match name {
        "background-repeat" => {
            if let Some(values) = list(value, repeat) {
                (style.background_repeat_x, style.background_repeat_y) = values[0];
                style.background_layers.repeats = values.into();
            }
        }
        "background-position" => {
            if let Some(values) = list(value, position) {
                style.background_position_x = values[0].0.clone();
                style.background_position_y = values[0].1.clone();
                style.background_layers.x = values.iter().map(|v| v.0.clone()).collect();
                style.background_layers.y = values.into_iter().map(|v| v.1).collect();
            }
        }
        "background-position-x" => replace_layers(
            &mut style.background_position_x,
            &mut style.background_layers.x,
            list(value, |part| parse_background_axis(part, true)),
        ),
        "background-position-y" => replace_layers(
            &mut style.background_position_y,
            &mut style.background_layers.y,
            list(value, |part| parse_background_axis(part, false)),
        ),
        "background-size" => replace_layers(
            &mut style.background_size,
            &mut style.background_layers.sizes,
            list(value, background_size::parse),
        ),
        _ => return false,
    }
    true
}

/// Sets the values of all layers, and the separate copy of the first one.
fn replace_layers<T: Clone>(first: &mut T, all: &mut Arc<[T]>, values: Option<Vec<T>>) {
    if let Some(values) = values {
        first.clone_from(&values[0]);
        *all = values.into();
    }
}

pub(in crate::engine::css) fn shorthand(style: &mut ComputedStyle, value: &str, base_url: &str) {
    let Some(layers) = list(value, |part| layer(part, base_url)) else {
        return;
    };
    if layers
        .iter()
        .take(layers.len().saturating_sub(1))
        .any(|layer| layer.color.is_some())
    {
        return;
    }
    let first = &layers[0];
    style.background_size = first.size.clone();
    style.background_position_x = first.position.0.clone();
    style.background_position_y = first.position.1.clone();
    (style.background_repeat_x, style.background_repeat_y) = first.repeat;
    style.background_current_color = false;
    style.background_color = layers
        .last()
        .and_then(|v| v.color)
        .unwrap_or(Color::TRANSPARENT);
    style.background_layers = layer_geometry(&layers);
    style.background_image = layer_images(layers);
}

fn layer_geometry(layers: &[Layer]) -> BackgroundLayers {
    BackgroundLayers {
        sizes: layers.iter().map(|v| v.size.clone()).collect(),
        x: layers.iter().map(|v| v.position.0.clone()).collect(),
        y: layers.iter().map(|v| v.position.1.clone()).collect(),
        repeats: layers.iter().map(|v| v.repeat).collect(),
    }
}

fn layer_images(layers: Vec<Layer>) -> BackgroundImages {
    let images = layers.into_iter().map(|v| v.image).collect::<Vec<_>>();
    BackgroundImages(if images == [ImageSource::None] {
        Vec::new()
    } else {
        images
    })
}

pub(in crate::engine::css) fn valid(value: &str) -> bool {
    list(value, |part| layer(part, "")).is_some_and(|layers| {
        layers.iter().all(|layer| layer.composite.is_none())
            && layers
                .iter()
                .take(layers.len().saturating_sub(1))
                .all(|layer| layer.color.is_none())
    })
}

pub(in crate::engine::css) fn apply_mask(
    style: &mut ComputedStyle,
    name: &str,
    value: &str,
    base: &str,
) {
    let standard = name.strip_prefix("-webkit-");
    let legacy = standard.is_some();
    match standard.unwrap_or(name) {
        "mask-composite" => {
            let values = list(value, |v| MaskComposite::parse(v, legacy));
            replace(&mut style.mask_composites, values);
        }
        "mask-image" => replace(&mut style.mask_image, images::parse(value, base, false)),
        "mask" => apply_mask_shorthand(style, value, base),
        "mask-position" => {
            if let Some(values) = list(value, position) {
                style.mask_layers.x = values.iter().map(|v| v.0.clone()).collect();
                style.mask_layers.y = values.into_iter().map(|v| v.1).collect();
            }
        }
        "mask-size" => replace(
            &mut style.mask_layers.sizes,
            list(value, background_size::parse),
        ),
        "mask-repeat" => replace(&mut style.mask_layers.repeats, list(value, repeat)),
        _ => {}
    }
}

/// Keeps the earlier value when the new one is invalid.
fn replace<T, V: Into<T>>(target: &mut T, value: Option<V>) {
    if let Some(value) = value {
        *target = value.into();
    }
}

fn apply_mask_shorthand(style: &mut ComputedStyle, value: &str, base: &str) {
    let Some(layers) = list(value, |v| layer(v, base)) else {
        return;
    };
    if layers.iter().any(|v| v.color.is_some()) {
        return;
    }
    style.mask_layers = layer_geometry(&layers);
    style.mask_composites = layers
        .iter()
        .map(|v| v.composite.unwrap_or_default())
        .collect();
    style.mask_image = layer_images(layers);
}

pub(in crate::engine::css) fn valid_mask(name: &str, value: &str) -> bool {
    match name.strip_prefix("-webkit-").unwrap_or(name) {
        "mask" => {
            list(value, |v| layer(v, "")).is_some_and(|v| v.iter().all(|v| v.color.is_none()))
        }
        "mask-image" => images::parse(value, "", false).is_some(),
        "mask-composite" => {
            let legacy = name.starts_with("-webkit-");
            list(value, |v| MaskComposite::parse(v, legacy)).is_some()
        }
        "mask-position" => list(value, position).is_some(),
        "mask-size" => list(value, background_size::parse).is_some(),
        "mask-repeat" => list(value, repeat).is_some(),
        _ => false,
    }
}

struct Layer {
    image: ImageSource,
    position: (Length, Length),
    size: BackgroundSize,
    repeat: (bool, bool),
    color: Option<Color>,
    /// Only `mask` accepts a compositing operator.
    composite: Option<MaskComposite>,
}

fn layer(value: &str, base_url: &str) -> Option<Layer> {
    let parts = borrowed_components(value)?;
    if parts.is_empty() {
        return None;
    }
    let mut layer = LayerParts::default();
    for part in parts {
        layer.add(part, base_url)?;
    }
    layer.finish()
}

/// The components of a layer, in groups that do not depend on the order between them.
#[derive(Default)]
struct LayerParts<'a> {
    image: Option<ImageSource>,
    color: Option<Color>,
    composite: Option<MaskComposite>,
    slash: bool,
    positions: Vec<&'a str>,
    sizes: Vec<&'a str>,
    repeats: Vec<&'a str>,
}

impl<'a> LayerParts<'a> {
    fn add(&mut self, part: &'a str, base_url: &str) -> Option<()> {
        if part == "/" {
            let allowed = !self.slash && !self.positions.is_empty();
            self.slash = true;
            return allowed.then_some(());
        }
        if let Some(parsed) = images::parse(part, base_url, false) {
            let image = parsed.0.into_iter().next();
            return fill_once(&mut self.image, image.unwrap_or(ImageSource::None));
        }
        if let Some(parsed) = parse_color(part) {
            return fill_once(&mut self.color, parsed);
        }
        if let Some(parsed) = MaskComposite::parse(part, false) {
            return fill_once(&mut self.composite, parsed);
        }
        if matches!(part, "repeat" | "no-repeat" | "repeat-x" | "repeat-y") {
            self.repeats.push(part);
        } else if self.slash {
            self.sizes.push(part);
        } else {
            self.positions.push(part);
        }
        Some(())
    }

    fn finish(self) -> Option<Layer> {
        Some(Layer {
            image: self.image.unwrap_or(ImageSource::None),
            color: self.color,
            composite: self.composite,
            position: if self.positions.is_empty() {
                (Length::Percent(0.0), Length::Percent(0.0))
            } else {
                position(&self.positions.join(" "))?
            },
            size: if self.slash {
                background_size::parse(&self.sizes.join(" "))?
            } else {
                BackgroundSize::Auto
            },
            repeat: if self.repeats.is_empty() {
                (true, true)
            } else {
                repeat(&self.repeats.join(" "))?
            },
        })
    }
}
