use super::*;

pub(super) fn property(style: &ComputedStyle, name: &str) -> Option<String> {
    let name = name.strip_prefix("-webkit-").unwrap_or(name);
    if let Some(suffix) = name.strip_prefix("mask-") {
        return mask_property(style, suffix);
    }
    let layers = &style.background_layers;
    let length =
        |value: &Length| lengths::serialize_computed_length(value.clone(), style.font_size);
    Some(match name {
        "background-position-x" => list(layers.x.iter().map(length)),
        "background-position-y" => list(layers.y.iter().map(length)),
        "background-position" => {
            let count = layers.x.len().max(layers.y.len());
            list((0..count).map(|i| {
                let x = &layers.x[i % layers.x.len()];
                let y = &layers.y[i % layers.y.len()];
                format!("{} {}", length(x), length(y))
            }))
        }
        "background-size" => list(layers.sizes.iter().map(|size| match size {
            BackgroundSize::Auto => "auto".into(),
            BackgroundSize::Cover => "cover".into(),
            BackgroundSize::Contain => "contain".into(),
            BackgroundSize::Explicit { width, height } => {
                format!("{} {}", length(width), length(height))
            }
        })),
        "background-repeat" => {
            let repeats = layers.repeats.iter().copied().map(repeat_text);
            repeats.collect::<Vec<_>>().join(", ")
        }
        _ => return None,
    })
}

fn mask_property(style: &ComputedStyle, suffix: &str) -> Option<String> {
    match suffix {
        "image" => Some(style.mask_image.css_text()),
        "composite" => {
            let operators = style.mask_composites.iter().map(|value| value.css_text());
            let text = operators.collect::<Vec<_>>().join(", ");
            Some(if text.is_empty() { "add".into() } else { text })
        }
        _ => {
            let mut view = style.clone();
            view.background_layers.clone_from(&style.mask_layers);
            property(&view, &format!("background-{suffix}"))
        }
    }
}

fn list(values: impl Iterator<Item = String>) -> String {
    values.collect::<Vec<_>>().join(", ")
}

fn repeat_text(repeat: (bool, bool)) -> &'static str {
    match repeat {
        (true, true) => "repeat",
        (false, false) => "no-repeat",
        (true, false) => "repeat-x",
        (false, true) => "repeat-y",
    }
}
