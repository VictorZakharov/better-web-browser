//! Comparisons that separate geometry-affecting style changes from paint-only changes.

use super::{ComputedStyle, Display, Length};

macro_rules! fields_equal {
    ($left:expr, $right:expr, [$($field:ident,)+]) => {
        $($left.$field == $right.$field)&&+
    };
}

impl ComputedStyle {
    pub(crate) fn retained_opacity_equivalent(&self, other: &Self) -> bool {
        // Crossing one creates/removes a stacking context (CSS Color 4 §3.3).
        if !self.has_opacity_group() || !other.has_opacity_group() {
            return false;
        }
        let mut normalized = other.clone();
        normalized.opacity = self.opacity;
        self == &normalized
    }

    /// Whether both styles paint a transform group and differ only in where it puts the element.
    /// Custom properties reach other elements through their own computed values.
    pub(crate) fn retained_transform_equivalent(&self, other: &Self) -> bool {
        if !self.keeps_transform_group() || !other.keeps_transform_group() {
            return false;
        }
        let mut normalized = other.clone();
        normalized.transform.clone_from(&self.transform);
        normalized.translate.clone_from(&self.translate);
        normalized.rotate.clone_from(&self.rotate);
        normalized.scale.clone_from(&self.scale);
        normalized
            .custom_properties
            .clone_from(&self.custom_properties);
        if self.opacity_track() == other.opacity_track() {
            normalized.composited.clone_from(&self.composited);
        }
        self == &normalized
    }

    /// Whether `other` differs from this style in nothing but variables, which paint nothing.
    pub(crate) fn differs_only_in_variables(&self, other: &Self) -> bool {
        if self.custom_properties == other.custom_properties {
            return false;
        }
        let mut normalized = other.clone();
        normalized
            .custom_properties
            .clone_from(&self.custom_properties);
        self == &normalized
    }

    /// Whether `other` differs from this style only in `color`, and that color reaches paint only
    /// through text runs, which record it as their `color_owner`. `currentColor` is resolved while
    /// painting, so a box whose borders, shadows or images use it is excluded, as are replaced
    /// elements and controls (checked by the caller, which has the node).
    /// https://www.w3.org/TR/css-color-4/#currentcolor-color
    pub(crate) fn text_color_equivalent(&self, other: &Self) -> bool {
        let mut normalized = other.clone();
        normalized.color = self.color;
        self == &normalized && !other.paints_current_color()
    }

    fn paints_current_color(&self) -> bool {
        let widths = [
            &self.border_width.top,
            &self.border_width.right,
            &self.border_width.bottom,
            &self.border_width.left,
        ];
        widths
            .iter()
            .zip(self.border_colors)
            .any(|(width, color)| color.is_none() && !matches!(width, Length::Px(0.0)))
            || self.box_shadows.iter().any(|shadow| shadow.color.is_none())
            || self
                .text_shadows
                .iter()
                .any(|shadow| shadow.color.is_none())
            || !self.background_image.is_none()
            || !self.mask_image.is_none()
    }

    /// A deferred full repaint may reuse current geometry, but not topology-changing
    /// inline decoration. Exact equality also rejects future non-color properties.
    pub(crate) fn deferred_paint_equivalent(&self, other: &Self) -> bool {
        if matches!(self.display, Display::Inline | Display::Contents)
            && (self.background_color.alpha == 0) != (other.background_color.alpha == 0)
        {
            return false;
        }
        // Clone only this changed style, never the document's entire style cache.
        let mut normalized = other.clone();
        normalized.color = self.color;
        normalized.background_color = self.background_color;
        // Decoration is ink, not scrollable overflow. The eventual full repaint
        // regenerates its items; no retained paint-item indices are patched here.
        // https://www.w3.org/TR/css-text-decor-3/#text-decoration-overflow
        normalized.text_decoration_underline = self.text_decoration_underline;
        normalized.text_decoration = self.text_decoration;
        self == &normalized
    }

    // Every field that can move or resize a box, or that paint keeps with the geometry.
    pub(crate) fn layout_equivalent(&self, other: &Self) -> bool {
        fields_equal!(
            self,
            other,
            [
                generated_content,
                display,
                position,
                zoom,
                float,
                clear,
                font_size,
                font_weight,
                italic,
                font_family,
                font_features,
                font_kerning,
                font_ligatures,
                font_numeric,
                font_small_caps,
                letter_spacing,
                word_spacing,
                line_height,
                text_align,
                direction,
                text_transform,
                white_space,
                word_break,
                overflow_wrap,
                // `text-overflow` only swaps the painted overflow marker, so it stays
                // paint-only. Clamp state changes the line boxes and must relayout.
                line_clamp,
                box_orient,
                legacy_webkit_box,
                width,
                height,
                min_width,
                min_height,
                max_width,
                max_height,
                margin,
                padding,
                border_width,
                top,
                right,
                bottom,
                left,
                transform,
                composited,
                translate,
                rotate,
                scale,
                transform_origin,
                transform_box,
                // Retained paint and native hit regions depend on the basic-shape clip.
                clip_path,
                mask_image,
                mask_layers,
                mask_composites,
                isolated,
                content_visibility_hidden,
                pointer_events,
                perspective_non_none,
                filter,
                transform_style_preserve_3d,
                contain_layout_or_paint,
                will_change_containing_block,
                will_change_transform,
                overflow_hidden,
                scrollbar_width,
                justify_content_end,
                align_items_center,
                flex_direction,
                justify_content,
                align_items,
                align_self,
                align_content,
                justify_self,
                justify_items,
                flex_wrap,
                flex_grow,
                flex_shrink,
                flex_basis,
                box_sizing,
                border_collapse,
                table_layout_fixed,
                border_spacing,
                object_fit,
                object_position,
                aspect_ratio,
                caption_side_bottom,
                vertical_align,
                list_style_type,
                grid_template_columns,
                grid_template_rows,
                grid_template_areas,
                grid_auto_columns,
                grid_auto_rows,
                grid_auto_flow,
                grid_column_gap,
                grid_row_gap,
                grid_area_name,
                grid_column_start,
                grid_column_end,
                grid_row_start,
                grid_row_end,
            ]
        )
    }
}

#[cfg(test)]
mod deferred_paint_tests;
