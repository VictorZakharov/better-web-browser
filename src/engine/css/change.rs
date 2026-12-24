//! Comparisons that separate geometry-affecting style changes from paint-only changes.

use super::{ComputedStyle, Display, Length};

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

    pub(crate) fn layout_equivalent(&self, other: &Self) -> bool {
        self.generated_content == other.generated_content
            && self.display == other.display
            && self.position == other.position
            && self.zoom == other.zoom
            && self.float == other.float
            && self.clear == other.clear
            && self.font_size == other.font_size
            && self.font_weight == other.font_weight
            && self.italic == other.italic
            && self.font_family == other.font_family
            && self.font_features == other.font_features
            && self.font_kerning == other.font_kerning
            && self.font_ligatures == other.font_ligatures
            && self.font_numeric == other.font_numeric
            && self.font_small_caps == other.font_small_caps
            && self.letter_spacing == other.letter_spacing
            && self.word_spacing == other.word_spacing
            && self.line_height == other.line_height
            && self.text_align == other.text_align
            && self.direction == other.direction
            && self.text_transform == other.text_transform
            && self.white_space == other.white_space
            // `text-overflow` only swaps the painted overflow marker, so it stays
            // paint-only. Clamp state changes the line boxes and must relayout.
            && self.line_clamp == other.line_clamp
            && self.box_orient == other.box_orient
            && self.legacy_webkit_box == other.legacy_webkit_box
            && self.width == other.width
            && self.height == other.height
            && self.min_width == other.min_width
            && self.min_height == other.min_height
            && self.max_width == other.max_width
            && self.max_height == other.max_height
            && self.margin == other.margin
            && self.padding == other.padding
            && self.border_width == other.border_width
            && self.top == other.top
            && self.right == other.right
            && self.bottom == other.bottom
            && self.left == other.left
            && self.transform == other.transform
            && self.composited == other.composited
            && self.translate == other.translate
            && self.rotate == other.rotate
            && self.scale == other.scale
            && self.transform_origin == other.transform_origin
            && self.transform_box == other.transform_box
            // Retained paint and native hit regions depend on the basic-shape clip.
            && self.clip_path == other.clip_path
            && self.mask_image == other.mask_image
            && self.mask_layers == other.mask_layers
            && self.mask_composites == other.mask_composites
            && self.isolated == other.isolated
            && self.content_visibility_hidden == other.content_visibility_hidden
            && self.pointer_events == other.pointer_events
            && self.perspective_non_none == other.perspective_non_none
            && self.filter == other.filter
            && self.transform_style_preserve_3d == other.transform_style_preserve_3d
            && self.contain_layout_or_paint == other.contain_layout_or_paint
            && self.will_change_containing_block == other.will_change_containing_block
            && self.will_change_transform == other.will_change_transform
            && self.overflow_hidden == other.overflow_hidden
            && self.scrollbar_width == other.scrollbar_width
            && self.justify_content_end == other.justify_content_end
            && self.align_items_center == other.align_items_center
            && self.flex_direction == other.flex_direction
            && self.justify_content == other.justify_content
            && self.align_items == other.align_items
            && self.align_self == other.align_self
            && self.align_content == other.align_content
            && self.justify_self == other.justify_self
            && self.justify_items == other.justify_items
            && self.flex_wrap == other.flex_wrap
            && self.flex_grow == other.flex_grow
            && self.flex_shrink == other.flex_shrink
            && self.flex_basis == other.flex_basis
            && self.box_sizing == other.box_sizing
            && self.border_collapse == other.border_collapse
            && self.border_spacing == other.border_spacing
            && self.object_fit == other.object_fit
            && self.object_position == other.object_position
            && self.aspect_ratio == other.aspect_ratio
            && self.caption_side_bottom == other.caption_side_bottom
            && self.vertical_align == other.vertical_align
            && self.list_style_type == other.list_style_type
            && self.grid_template_columns == other.grid_template_columns
            && self.grid_template_rows == other.grid_template_rows
            && self.grid_template_areas == other.grid_template_areas
            && self.grid_auto_columns == other.grid_auto_columns
            && self.grid_auto_rows == other.grid_auto_rows
            && self.grid_auto_flow == other.grid_auto_flow
            && self.grid_column_gap == other.grid_column_gap
            && self.grid_row_gap == other.grid_row_gap
            && self.grid_area_name == other.grid_area_name
            && self.grid_column_start == other.grid_column_start
            && self.grid_column_end == other.grid_column_end
            && self.grid_row_start == other.grid_row_start
            && self.grid_row_end == other.grid_row_end
    }
}

#[cfg(test)]
mod deferred_paint_tests;
