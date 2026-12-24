//! CSS-wide keyword resolution over the engine's supported computed properties.

use super::*;
mod backgrounds;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CssWideKeyword {
    Inherit,
    Initial,
    Unset,
    Revert,
    RevertLayer,
}

impl CssWideKeyword {
    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "inherit" => Some(Self::Inherit),
            "initial" => Some(Self::Initial),
            "unset" => Some(Self::Unset),
            "revert" => Some(Self::Revert),
            "revert-layer" => Some(Self::RevertLayer),
            _ => None,
        }
    }
}

pub(super) fn apply_css_wide_keyword(
    style: &mut ComputedStyle,
    property: &str,
    value: &str,
    parent: Option<&ComputedStyle>,
    lower_origin: &ComputedStyle,
    layer_start: &ComputedStyle,
) -> bool {
    let Some(keyword) = CssWideKeyword::parse(value) else {
        return false;
    };
    let initial = ComputedStyle::initial();
    let unset = (property == "all").then(|| ComputedStyle::inherit_from(parent));
    if keyword == CssWideKeyword::Inherit && !is_inherited_property(property) {
        cascade::style_reads::note_parent();
    }
    let source = match keyword {
        CssWideKeyword::Inherit => parent.unwrap_or(&initial),
        CssWideKeyword::Initial => &initial,
        CssWideKeyword::Unset if property == "all" => unset.as_ref().unwrap(),
        CssWideKeyword::Unset if is_inherited_property(property) => parent.unwrap_or(&initial),
        CssWideKeyword::Unset => &initial,
        CssWideKeyword::Revert => lower_origin,
        CssWideKeyword::RevertLayer => layer_start,
    };
    copy_property(style, source, property);
    true
}

pub(super) fn supports_css_wide_keyword(property: &str, value: &str) -> bool {
    CssWideKeyword::parse(value).is_some() && is_supported_property(property)
}

fn is_inherited_property(property: &str) -> bool {
    matches!(
        property,
        "color"
            | "fill"
            | "stroke"
            | "scrollbar-color"
            | "direction"
            | "border-collapse"
            | "border-spacing"
            | "caption-side"
            | "font"
            | "font-family"
            | "font-feature-settings"
            | "font-kerning"
            | "font-variant"
            | "font-variant-ligatures"
            | "font-variant-numeric"
            | "font-variant-caps"
            | "font-size"
            | "font-style"
            | "font-weight"
            | "letter-spacing"
            | "line-height"
            | "list-style"
            | "list-style-type"
            | "text-align"
            | "text-transform"
            | "text-shadow"
            | "visibility"
            | "pointer-events"
            | "white-space"
            | "word-spacing"
            | "accent-color"
            | "cursor"
            | "image-rendering"
    )
}

fn is_supported_property(property: &str) -> bool {
    if let Some(mapping) = super::properties::logical::mapping(property, Direction::Ltr) {
        return is_supported_property(mapping.sides[0]);
    }
    let mut probe = ComputedStyle::initial();
    let source = probe.clone();
    copy_property(&mut probe, &source, property)
}

fn copy_property(style: &mut ComputedStyle, source: &ComputedStyle, property: &str) -> bool {
    if backgrounds::copy(style, source, property) {
        return true;
    }
    if property == "transition" {
        style.transition = Arc::clone(&source.transition);
        return true;
    }
    if values::transitions::supported_property(property) {
        return Arc::make_mut(&mut style.transition).copy_property(&source.transition, property);
    }
    style
        .scalar_calculations
        .copy_property(&source.scalar_calculations, property);
    if property == "animation" {
        style.animation = Arc::clone(&source.animation);
        return true;
    }
    if values::animations::supported_property(property) {
        Arc::make_mut(&mut style.animation).copy_property(&source.animation, property);
        return true;
    }
    match property {
        "appearance" | "-webkit-appearance" => style.appearance = source.appearance,
        "cursor" => style.cursor = source.cursor,
        "accent-color" => style.accent_color = source.accent_color.inherited(source.color),
        "box-shadow" => style.box_shadows.clone_from(&source.box_shadows),
        "text-shadow" => style.text_shadows.clone_from(&source.text_shadows),
        "scrollbar-color" => style.scrollbar_color = source.scrollbar_color,
        "scrollbar-width" => style.scrollbar_width = source.scrollbar_width,
        "zoom" => style.zoom = source.zoom,
        "all" => {
            let custom_properties = Arc::clone(&style.custom_properties);
            // The all shorthand excludes direction, unicode-bidi and custom properties.
            // https://drafts.csswg.org/css-cascade-5/#all-shorthand
            let direction = style.direction;
            *style = source.clone();
            style.direction = direction;
            style.custom_properties = custom_properties;
        }
        "content" => style
            .generated_content
            .clone_from(&source.generated_content),
        "display" => {
            style.display = source.display;
            style.legacy_webkit_box = source.legacy_webkit_box;
        }
        "position" => style.position = source.position,
        "z-index" => style.z_index = source.z_index,
        "float" => style.float = source.float,
        "clear" => style.clear = source.clear,
        "color" => style.color = source.color,
        "fill" => style.svg_fill.clone_from(&source.svg_fill),
        "stroke" => style.svg_stroke.clone_from(&source.svg_stroke),
        "object-fit" => style.object_fit = source.object_fit,
        "image-rendering" => style.image_rendering = source.image_rendering,
        "object-position" => style.object_position = source.object_position.clone(),
        "aspect-ratio" => style.aspect_ratio = source.aspect_ratio,
        "font" => {
            style.font_size = source.font_size;
            style.font_weight = source.font_weight;
            style.italic = source.italic;
            style.font_family.clone_from(&source.font_family);
            style.font_features.clone_from(&source.font_features);
            style.font_kerning = source.font_kerning;
            style.font_ligatures = source.font_ligatures;
            style.font_numeric = source.font_numeric;
            style.font_small_caps = source.font_small_caps;
            style.line_height = source.line_height;
            style.line_height_value = source.line_height_value.clone();
        }
        "font-size" => style.font_size = source.font_size,
        "font-weight" => style.font_weight = source.font_weight,
        "font-feature-settings" => style.font_features.clone_from(&source.font_features),
        "font-kerning" => style.font_kerning = source.font_kerning,
        "font-variant-ligatures" => style.font_ligatures = source.font_ligatures,
        "font-variant-numeric" => style.font_numeric = source.font_numeric,
        "font-variant-caps" => style.font_small_caps = source.font_small_caps,
        "font-variant" => {
            style.font_ligatures = source.font_ligatures;
            style.font_numeric = source.font_numeric;
            style.font_small_caps = source.font_small_caps;
        }
        "font-style" => style.italic = source.italic,
        "font-family" => style.font_family.clone_from(&source.font_family),
        "letter-spacing" | "word-spacing" => style.copy_spacing(source, property),
        "line-height" => {
            style.line_height = source.line_height;
            style.line_height_value = source.line_height_value.clone();
        }
        "text-align" => style.text_align = source.text_align,
        "direction" => style.direction = source.direction,
        "text-transform" => style.text_transform = source.text_transform,
        "white-space" => style.white_space = source.white_space,
        "text-overflow" => style.text_overflow = source.text_overflow,
        "-webkit-line-clamp" => style.line_clamp = source.line_clamp,
        "-webkit-box-orient" => style.box_orient = source.box_orient,
        "text-decoration" | "-webkit-text-decoration" => {
            style.text_decoration_underline = source.text_decoration_underline;
            style.text_decoration = source.text_decoration;
        }
        "text-decoration-line" | "-webkit-text-decoration-line" => {
            style.text_decoration_underline = source.text_decoration_underline
        }
        "text-decoration-style" | "-webkit-text-decoration-style" => {
            style.text_decoration.style = source.text_decoration.style;
        }
        "text-decoration-color" | "-webkit-text-decoration-color" => {
            style.text_decoration.color = source.text_decoration.color;
        }
        "isolation" => style.isolated = source.isolated,
        "width" => style.width = source.width.clone(),
        "height" => style.height = source.height.clone(),
        "min-width" => style.min_width = source.min_width.clone(),
        "min-height" => style.min_height = source.min_height.clone(),
        "max-width" => style.max_width = source.max_width.clone(),
        "max-height" => style.max_height = source.max_height.clone(),
        "top" => style.top = source.top.clone(),
        "right" => style.right = source.right.clone(),
        "bottom" => style.bottom = source.bottom.clone(),
        "left" => style.left = source.left.clone(),
        "inset" => {
            style.top = source.top.clone();
            style.right = source.right.clone();
            style.bottom = source.bottom.clone();
            style.left = source.left.clone();
        }
        "margin" => style.margin = source.margin.clone(),
        "margin-top" => style.margin.top = source.margin.top.clone(),
        "margin-right" => style.margin.right = source.margin.right.clone(),
        "margin-bottom" => style.margin.bottom = source.margin.bottom.clone(),
        "margin-left" => style.margin.left = source.margin.left.clone(),
        "padding" => style.padding = source.padding.clone(),
        "padding-top" => style.padding.top = source.padding.top.clone(),
        "padding-right" => style.padding.right = source.padding.right.clone(),
        "padding-bottom" => style.padding.bottom = source.padding.bottom.clone(),
        "padding-left" => style.padding.left = source.padding.left.clone(),
        "scroll-margin" => style.scroll_margin = source.scroll_margin.clone(),
        "scroll-margin-top" => style.scroll_margin.top = source.scroll_margin.top.clone(),
        "scroll-margin-right" => style.scroll_margin.right = source.scroll_margin.right.clone(),
        "scroll-margin-bottom" => style.scroll_margin.bottom = source.scroll_margin.bottom.clone(),
        "scroll-margin-left" => style.scroll_margin.left = source.scroll_margin.left.clone(),
        "scroll-padding" => style.scroll_padding = source.scroll_padding.clone(),
        "scroll-padding-top" => style.scroll_padding.top = source.scroll_padding.top.clone(),
        "scroll-padding-right" => style.scroll_padding.right = source.scroll_padding.right.clone(),
        "scroll-padding-bottom" => {
            style.scroll_padding.bottom = source.scroll_padding.bottom.clone()
        }
        "scroll-padding-left" => style.scroll_padding.left = source.scroll_padding.left.clone(),
        "border-width" => style.border_width = source.border_width.clone(),
        "border-top-width" => style.border_width.top = source.border_width.top.clone(),
        "border-right-width" => style.border_width.right = source.border_width.right.clone(),
        "border-bottom-width" => style.border_width.bottom = source.border_width.bottom.clone(),
        "border-left-width" => style.border_width.left = source.border_width.left.clone(),
        "border-color" => style.border_colors = source.border_colors,
        "border-top-color" | "border-right-color" | "border-bottom-color" | "border-left-color" => {
            let side = values::borders::color_side(property).unwrap();
            style.border_colors[side] = source.border_colors[side];
        }
        "border" => {
            style.border_width = source.border_width.clone();
            style.border_colors = source.border_colors;
        }
        "border-top" => {
            style.border_width.top = source.border_width.top.clone();
            style.border_colors[0] = source.border_colors[0];
        }
        "border-right" => {
            style.border_width.right = source.border_width.right.clone();
            style.border_colors[1] = source.border_colors[1];
        }
        "border-bottom" => {
            style.border_width.bottom = source.border_width.bottom.clone();
            style.border_colors[2] = source.border_colors[2];
        }
        "border-left" => {
            style.border_width.left = source.border_width.left.clone();
            style.border_colors[3] = source.border_colors[3];
        }
        "border-radius" => style.border_radius = source.border_radius.clone(),
        "border-collapse" => style.border_collapse = source.border_collapse,
        "border-spacing" => style.border_spacing = source.border_spacing.clone(),
        "caption-side" => style.caption_side_bottom = source.caption_side_bottom,
        "vertical-align" => style.vertical_align = source.vertical_align,
        "visibility" => style.visibility = source.visibility,
        "content-visibility" => style.content_visibility_hidden = source.content_visibility_hidden,
        "pointer-events" => style.pointer_events = source.pointer_events,
        "opacity" => style.opacity = source.opacity,
        "transform" => style.transform.clone_from(&source.transform),
        "translate" => style.translate.clone_from(&source.translate),
        "scale" => style.scale.clone_from(&source.scale),
        "rotate" => style.rotate.clone_from(&source.rotate),
        "transform-origin" => style.transform_origin.clone_from(&source.transform_origin),
        "transform-box" => style.transform_box = source.transform_box,
        "perspective" => style.perspective_non_none = source.perspective_non_none,
        "filter" => style.filter = source.filter.clone(),
        "transform-style" => style.transform_style_preserve_3d = source.transform_style_preserve_3d,
        "contain" => style.contain_layout_or_paint = source.contain_layout_or_paint,
        "will-change" => {
            style.will_change_containing_block = source.will_change_containing_block;
            style.will_change_transform = source.will_change_transform;
        }
        "overflow" | "overflow-x" | "overflow-y" => style.copy_overflow(property, source),
        "justify-content" | "-webkit-justify-content" | "-webkit-box-pack" => {
            style.justify_content_end = source.justify_content_end;
            style.justify_content = source.justify_content;
        }
        "align-items" | "-webkit-align-items" | "-webkit-box-align" => {
            style.align_items_center = source.align_items_center;
            style.align_items = source.align_items;
        }
        "align-content" => style.align_content = source.align_content,
        "justify-self" => style.justify_self = source.justify_self,
        "justify-items" => style.justify_items = source.justify_items,
        "align-self" => style.align_self = source.align_self,
        "flex-direction" | "-webkit-flex-direction" | "-moz-flex-direction" => {
            style.flex_direction = source.flex_direction
        }
        "flex-wrap" | "-webkit-flex-wrap" | "-moz-flex-wrap" => style.flex_wrap = source.flex_wrap,
        "flex-flow" | "-webkit-flex-flow" | "-moz-flex-flow" => {
            style.flex_direction = source.flex_direction;
            style.flex_wrap = source.flex_wrap;
        }
        "flex-grow" | "-webkit-flex-grow" | "-moz-flex-grow" | "-webkit-box-flex" => {
            style.flex_grow = source.flex_grow
        }
        "flex-shrink" | "-webkit-flex-shrink" | "-moz-flex-shrink" => {
            style.flex_shrink = source.flex_shrink
        }
        "flex-basis" | "-webkit-flex-basis" | "-moz-flex-basis" => {
            style.flex_basis = source.flex_basis.clone()
        }
        "flex" | "-webkit-flex" | "-moz-flex" => {
            style.flex_grow = source.flex_grow;
            style.flex_shrink = source.flex_shrink;
            style.flex_basis = source.flex_basis.clone();
        }
        "box-sizing" | "-webkit-box-sizing" => style.box_sizing = source.box_sizing,
        "list-style" | "list-style-type" => style.list_style_type = source.list_style_type,
        "grid-template-columns" | "-ms-grid-columns" => style
            .grid_template_columns
            .clone_from(&source.grid_template_columns),
        "grid-template-rows" | "-ms-grid-rows" => style
            .grid_template_rows
            .clone_from(&source.grid_template_rows),
        "grid-template-areas" => style
            .grid_template_areas
            .clone_from(&source.grid_template_areas),
        "grid-template" => {
            style
                .grid_template_columns
                .clone_from(&source.grid_template_columns);
            style
                .grid_template_rows
                .clone_from(&source.grid_template_rows);
            style
                .grid_template_areas
                .clone_from(&source.grid_template_areas);
        }
        "grid-auto-columns" => style
            .grid_auto_columns
            .clone_from(&source.grid_auto_columns),
        "grid-auto-rows" => style.grid_auto_rows.clone_from(&source.grid_auto_rows),
        "grid-auto-flow" => style.grid_auto_flow = source.grid_auto_flow,
        "column-gap" | "grid-column-gap" => style.grid_column_gap = source.grid_column_gap.clone(),
        "row-gap" | "grid-row-gap" => style.grid_row_gap = source.grid_row_gap.clone(),
        "gap" | "grid-gap" => {
            style.grid_column_gap = source.grid_column_gap.clone();
            style.grid_row_gap = source.grid_row_gap.clone();
        }
        "grid-column-start" | "-ms-grid-column" => {
            style.grid_column_start = source.grid_column_start
        }
        "grid-column-end" => style.grid_column_end = source.grid_column_end,
        "grid-row-start" | "-ms-grid-row" => style.grid_row_start = source.grid_row_start,
        "grid-row-end" => style.grid_row_end = source.grid_row_end,
        "grid-column" => {
            style.grid_column_start = source.grid_column_start;
            style.grid_column_end = source.grid_column_end;
        }
        "grid-row" => {
            style.grid_row_start = source.grid_row_start;
            style.grid_row_end = source.grid_row_end;
        }
        "grid-area" => {
            style.grid_area_name.clone_from(&source.grid_area_name);
            style.grid_column_start = source.grid_column_start;
            style.grid_column_end = source.grid_column_end;
            style.grid_row_start = source.grid_row_start;
            style.grid_row_end = source.grid_row_end;
        }
        _ => return false,
    }
    true
}
