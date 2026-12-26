//! Color, visibility, effects, transforms and native-control appearance.

use super::cssom::{serialize_color, serialize_number};
use super::transform::{individual, individual_linear, origin, parse_transform};
use super::values::{box_shadow, scalars::NumberValue, scrollbars, svg_paint::SvgPaint};
use super::*;

fn is_paint(candidate: &Candidate<'_>) -> bool {
    SvgPaint::parse(candidate.value).is_some()
}

pub(super) const PROPERTIES: &[Property] = &[
    Property::new(&["color"])
        .inherited()
        .apply(|style, v| {
            if v.value.eq_ignore_ascii_case("currentcolor") {
                style.color = v.parent.map_or(Color::BLACK, |parent| parent.color);
            } else {
                set(&mut style.color, parse_color(v.value));
            }
        })
        .copy(|style, source, _| style.color = source.color)
        .css_text(|style, _| serialize_color(style.color))
        .accepts(|v| v.value == "currentcolor" || parse_color(v.value).is_some()),
    Property::new(&["fill"])
        .inherited()
        .apply(|style, v| set(&mut style.svg_fill, SvgPaint::parse(v.value)))
        .copy(|style, source, _| style.svg_fill.clone_from(&source.svg_fill))
        .css_text(|style, _| style.svg_fill.css_text(style.color))
        .accepts(is_paint),
    Property::new(&["stroke"])
        .inherited()
        .apply(|style, v| set(&mut style.svg_stroke, SvgPaint::parse(v.value)))
        .copy(|style, source, _| style.svg_stroke.clone_from(&source.svg_stroke))
        .css_text(|style, _| style.svg_stroke.css_text(style.color))
        .accepts(is_paint),
    Property::new(&["opacity"])
        .apply(|style, v| {
            if let Some(value) = NumberValue::opacity(v.value) {
                let pending = &mut style.scalar_calculations.opacity;
                value.assign(&mut style.opacity, pending);
            }
        })
        .copy(|style, source, _| {
            style.opacity = source.opacity;
            let pending = &source.scalar_calculations.opacity;
            style.scalar_calculations.opacity.clone_from(pending);
        })
        .css_text(|style, _| serialize_number(style.opacity))
        .accepts(|v| {
            supports::single_component_or_calc(v.value) && NumberValue::opacity(v.value).is_some()
        }),
    Property::new(&["visibility"])
        .inherited()
        .apply(|style, v| style.visibility = v.value != "hidden" && v.value != "collapse")
        .copy(|style, source, _| style.visibility = source.visibility)
        .css_text(|style, _| {
            if style.visibility {
                "visible".into()
            } else {
                "hidden".into()
            }
        })
        .accepts(|v| matches!(v.value, "visible" | "hidden" | "collapse")),
    Property::new(&["content-visibility"])
        .apply(|style, v| {
            if matches!(v.value, "visible" | "hidden") {
                style.content_visibility_hidden = v.value == "hidden";
            }
        })
        .copy(|style, source, _| {
            style.content_visibility_hidden = source.content_visibility_hidden;
        })
        .css_text(|style, _| {
            if style.content_visibility_hidden {
                "hidden".into()
            } else {
                "visible".into()
            }
        })
        .accepts(|v| matches!(v.value, "visible" | "hidden")),
    Property::new(&["pointer-events"])
        .inherited()
        .apply(|style, v| {
            if matches!(v.value, "auto" | "none") {
                style.pointer_events = v.value == "auto";
            }
        })
        .copy(|style, source, _| style.pointer_events = source.pointer_events)
        .css_text(|style, _| {
            if style.pointer_events {
                "auto".into()
            } else {
                "none".into()
            }
        })
        .accepts(|v| matches!(v.value, "auto" | "none")),
    Property::new(&["isolation"])
        .apply(|style, v| {
            if matches!(v.value, "auto" | "isolate") {
                style.isolated = v.value == "isolate";
            }
        })
        .copy(|style, source, _| style.isolated = source.isolated)
        .css_text(|style, _| {
            if style.isolated {
                "isolate".into()
            } else {
                "auto".into()
            }
        })
        .accepts(|v| matches!(v.value, "auto" | "isolate")),
    Property::new(&["box-shadow"])
        .apply(|style, v| set(&mut style.box_shadows, box_shadow::parse(v.value)))
        .copy(|style, source, _| style.box_shadows.clone_from(&source.box_shadows))
        .css_text(|style, _| shadows_text(style, &style.box_shadows))
        .accepts(|v| box_shadow::parse(v.value).is_some()),
    Property::new(&["filter"])
        .rendering_incomplete()
        .apply(|style, v| {
            let filter = values::filter::FilterList::parse(v.value);
            set(&mut style.filter, filter);
        })
        .copy(|style, source, _| style.filter = source.filter.clone())
        .css_text(|style, _| style.filter.css_text().into()),
    Property::new(&["image-rendering"])
        .inherited()
        .apply(|style, v| set(&mut style.image_rendering, ImageRendering::parse(v.value)))
        .copy(|style, source, _| style.image_rendering = source.image_rendering)
        .css_text(|style, _| style.image_rendering.css_text().to_string())
        .accepts(|v| ImageRendering::parse(v.value).is_some()),
    Property::new(&["transform"])
        .apply(|style, v| set(&mut style.transform, parse_transform(v.value)))
        .copy(|style, source, _| style.transform.clone_from(&source.transform))
        .css_text(|style, _| transform::serialize_transform(&style.transform))
        .accepts(|v| parse_transform(v.value).is_some()),
    Property::new(&["translate"])
        .apply(|style, v| {
            let translate = individual::IndividualTranslate::parse(v.value);
            set(&mut style.translate, translate);
        })
        .copy(|style, source, _| style.translate.clone_from(&source.translate))
        .css_text(|style, _| style.translate.css_text())
        .accepts(|v| individual::IndividualTranslate::parse(v.value).is_some()),
    Property::new(&["scale"])
        .apply(|style, v| {
            let scale = individual_linear::IndividualScale::parse(v.value);
            set(&mut style.scale, scale);
        })
        .copy(|style, source, _| style.scale.clone_from(&source.scale))
        .css_text(|style, _| style.scale.css_text())
        .accepts(|v| individual_linear::IndividualScale::parse(v.value).is_some()),
    Property::new(&["rotate"])
        .apply(|style, v| {
            let rotate = individual_linear::IndividualRotate::parse(v.value);
            set(&mut style.rotate, rotate);
        })
        .copy(|style, source, _| style.rotate.clone_from(&source.rotate))
        .css_text(|style, _| style.rotate.css_text())
        .accepts(|v| individual_linear::IndividualRotate::parse(v.value).is_some()),
    Property::new(&["transform-origin"])
        .apply(|style, v| {
            let origin = origin::TransformOrigin::parse(v.value);
            set(&mut style.transform_origin, origin);
        })
        .copy(|style, source, _| style.transform_origin.clone_from(&source.transform_origin))
        .css_text(|style, _| style.transform_origin.css_text(style.font_size))
        .accepts(|v| origin::TransformOrigin::parse(v.value).is_some()),
    Property::new(&["transform-box"])
        .apply(|style, v| {
            let reference = origin::TransformBox::parse(v.value);
            set(&mut style.transform_box, reference);
        })
        .copy(|style, source, _| style.transform_box = source.transform_box)
        .css_text(|style, _| style.transform_box.css_text().into())
        .accepts(|v| origin::TransformBox::parse(v.value).is_some()),
    Property::new(&["perspective"])
        .rendering_incomplete()
        .apply(|style, v| {
            style.perspective_non_none = v.value != "none" && parse_length(v.value).is_some();
        })
        .copy(|style, source, _| style.perspective_non_none = source.perspective_non_none),
    Property::new(&["transform-style"])
        .rendering_incomplete()
        .apply(|style, v| style.transform_style_preserve_3d = v.value == "preserve-3d")
        .copy(|style, source, _| {
            style.transform_style_preserve_3d = source.transform_style_preserve_3d;
        })
        .css_text(|style, _| {
            if style.transform_style_preserve_3d {
                "preserve-3d".into()
            } else {
                "flat".into()
            }
        }),
    Property::new(&["will-change"])
        .apply(|style, v| {
            let names =
                |wanted: &[&str]| v.value.split(',').any(|name| wanted.contains(&name.trim()));
            style.will_change_transform = names(&["transform", "translate", "rotate", "scale"]);
            style.will_change_containing_block =
                style.will_change_transform || names(&["perspective", "filter"]);
        })
        .copy(|style, source, _| {
            style.will_change_containing_block = source.will_change_containing_block;
            style.will_change_transform = source.will_change_transform;
        }),
    Property::new(&["appearance", "-webkit-appearance"])
        .rendering_incomplete()
        .apply(|style, v| set(&mut style.appearance, Appearance::parse(v.value)))
        .copy(|style, source, _| style.appearance = source.appearance)
        .css_text(|style, _| style.appearance.as_css().into())
        .css_text_for_aliases()
        .accepts(|v| Appearance::parse(v.value).is_some()),
    Property::new(&["accent-color"])
        .inherited()
        .rendering_incomplete()
        .apply(|style, v| set(&mut style.accent_color, AccentColor::parse(v.value)))
        .copy(|style, source, _| {
            style.accent_color = source.accent_color.inherited(source.color);
        })
        .css_text(|style, _| {
            let color = style.accent_color.resolve(style.color);
            color.map_or_else(|| "auto".into(), serialize_color)
        })
        .accepts(|v| AccentColor::parse(v.value).is_some()),
    Property::new(&["cursor"])
        .inherited()
        .apply(|style, v| set(&mut style.cursor, Cursor::parse(v.value)))
        .copy(|style, source, _| style.cursor = source.cursor)
        .css_text(|style, _| style.cursor.css_text().into()),
    Property::new(&["scrollbar-width"])
        .apply(|style, v| {
            let width = scrollbars::ScrollbarWidth::parse(v.value);
            set(&mut style.scrollbar_width, width);
        })
        .copy(|style, source, _| style.scrollbar_width = source.scrollbar_width)
        .css_text(|style, _| style.scrollbar_width.css_text().into())
        .accepts(|v| scrollbars::ScrollbarWidth::parse(v.value).is_some()),
    Property::new(&["scrollbar-color"])
        .inherited()
        .apply(|style, v| set(&mut style.scrollbar_color, scrollbars::colors(v.value)))
        .copy(|style, source, _| style.scrollbar_color = source.scrollbar_color)
        .css_text(|style, _| {
            style.scrollbar_color.map_or_else(
                || "auto".into(),
                |(thumb, track)| format!("{} {}", serialize_color(thumb), serialize_color(track)),
            )
        })
        .accepts(|v| scrollbars::colors(v.value).is_some()),
];

pub(super) fn shadows_text(style: &ComputedStyle, shadows: &[box_shadow::BoxShadow]) -> String {
    if shadows.is_empty() {
        return "none".into();
    }
    let shadows = shadows.iter().map(|shadow| shadow.css_text(style));
    shadows.collect::<Vec<_>>().join(", ")
}
