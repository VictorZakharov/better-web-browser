//! Renderer-owned normalization for page-derived presentation geometry.

use super::PresentedLayout;
use super::layout::groups::{GroupKind, group_edge};
use crate::engine::layout::StickyLayer;
use crate::engine::{ControlSpec, DisplayItem, FontSpec, LayoutOutput, PositionedGlyph, RectF};
use crate::limits::{MAX_PRESENTATION_COORDINATE, MAX_URL_BYTES};
use std::sync::Arc;
#[cfg(test)]
mod affine_tests;
#[cfg(test)]
mod tests;

pub(super) fn sanitize(layout: &LayoutOutput) -> PresentedLayout {
    let mut paint = PaintFilter::with_capacity(layout.items.len());
    for item in &layout.items {
        paint.push(item);
    }
    paint.offsets.push(paint.items.len());
    let before_groups = paint.items.len();
    retain_balanced_display_groups(&mut paint.items);
    paint.dropped |= paint.items.len() != before_groups;
    PresentedLayout {
        sticky_layers: retained_sticky_layers(&layout.sticky_layers, &paint),
        content_height: content_height(layout.content_height, &paint.items),
        items: paint.items,
        background: layout.background,
        forms: layout.forms.values().cloned().collect(),
    }
}

/// The items that may be presented, and where each layout item ended up among them.
struct PaintFilter {
    offsets: Vec<usize>,
    items: Vec<DisplayItem>,
    /// Paint that should have been presented was left out.
    dropped: bool,
    invalid_transform_depth: usize,
}

impl PaintFilter {
    fn with_capacity(items: usize) -> Self {
        Self {
            offsets: Vec::with_capacity(items + 1),
            items: Vec::with_capacity(items),
            dropped: false,
            invalid_transform_depth: 0,
        }
    }

    fn push(&mut self, item: &DisplayItem) {
        self.offsets.push(self.items.len());
        if self.inside_invalid_transform(item) {
            self.dropped = true;
            return;
        }
        let local = matches!(
            item,
            DisplayItem::NodeBoundary { .. } | DisplayItem::PaintBoundary { .. }
        );
        if let Some(item) = sanitize_item(item.clone()) {
            self.items.push(item);
        } else if !local {
            self.dropped = true;
        }
    }

    /// A transform that cannot be presented takes everything up to its end with it.
    fn inside_invalid_transform(&mut self, item: &DisplayItem) -> bool {
        if self.invalid_transform_depth > 0 {
            match item {
                DisplayItem::BeginTransform { .. } => self.invalid_transform_depth += 1,
                DisplayItem::EndTransform { .. } => self.invalid_transform_depth -= 1,
                _ => {}
            }
            return true;
        }
        if let DisplayItem::BeginTransform { bounds, matrix, .. } = item
            && (!super::layout::affine::valid(*matrix) || sanitize_rect(*bounds).is_none())
        {
            self.invalid_transform_depth = 1;
            return true;
        }
        false
    }
}

fn retained_sticky_layers(layers: &[StickyLayer], paint: &PaintFilter) -> Vec<StickyLayer> {
    let offsets = &paint.offsets;
    if paint.dropped || super::layout::sticky::validate(layers, offsets.len() - 1).is_err() {
        // Malformed paint was contained; no retained range may refer to its old indices.
        return Vec::new();
    }
    let mut layers = layers.to_vec();
    for layer in &mut layers {
        layer.items = offsets[layer.items.start]..offsets[layer.items.end];
    }
    layers
}

fn content_height(height: f32, items: &[DisplayItem]) -> f32 {
    if height.is_finite() {
        return nonnegative(height);
    }
    items
        .iter()
        .filter_map(item_rect)
        .map(RectF::bottom)
        .filter(|bottom| bottom.is_finite())
        .fold(0.0_f32, f32::max)
        .clamp(0.0, MAX_PRESENTATION_COORDINATE)
}

fn sanitize_item(mut item: DisplayItem) -> Option<DisplayItem> {
    let rect = presented_rect_mut(&mut item)?;
    *rect = sanitize_rect(*rect)?;
    match &mut item {
        DisplayItem::BeginOpacity { opacity, track, .. } => {
            *opacity = finite_or(*opacity, 1.0).clamp(0.0, 1.0);
            track.take_if(|track| !super::layout::motion::valid_opacity(track));
        }
        DisplayItem::BeginTransform { motion, .. } => {
            motion.take_if(|motion| !super::layout::motion::valid(motion));
        }
        DisplayItem::SolidRect { radius, .. } => *radius = nonnegative(*radius),
        DisplayItem::BorderRect { widths, radius, .. } => {
            *widths = sanitize_edges(*widths);
            *radius = nonnegative(*radius);
        }
        DisplayItem::Text { font, glyphs, .. } => {
            sanitize_font(font);
            sanitize_glyphs(glyphs);
        }
        DisplayItem::Control(spec) => sanitize_control(spec),
        _ => sanitize_resource(&mut item)?,
    }
    Some(item)
}

/// The rectangle that places an item, or `None` for an item that never leaves the renderer.
fn presented_rect_mut(item: &mut DisplayItem) -> Option<&mut RectF> {
    match item {
        DisplayItem::NodeBoundary { .. }
        | DisplayItem::PaintBoundary { .. }
        | DisplayItem::CssGradient { .. }
        | DisplayItem::CssBoxShadow { .. }
        | DisplayItem::BeginCssMask { .. }
        | DisplayItem::EmbeddedFrame { .. } => None,
        DisplayItem::BeginClip { bounds }
        | DisplayItem::EndClip { bounds }
        | DisplayItem::BeginOpacity { bounds, .. }
        | DisplayItem::EndOpacity { bounds }
        | DisplayItem::BeginTransform { bounds, .. }
        | DisplayItem::EndTransform { bounds }
        | DisplayItem::BeginMask { bounds, .. }
        | DisplayItem::EndMask { bounds } => Some(bounds),
        DisplayItem::SolidRect { rect, .. }
        | DisplayItem::BorderRect { rect, .. }
        | DisplayItem::Text { rect, .. }
        | DisplayItem::Image { rect, .. } => Some(rect),
        DisplayItem::BackgroundImage { clip_rect, .. } => Some(clip_rect),
        DisplayItem::Control(spec) => Some(&mut spec.rect),
    }
}

/// Checks the parts of items that name a resource; `None` drops the item.
fn sanitize_resource(item: &mut DisplayItem) -> Option<()> {
    let url = match item {
        DisplayItem::BeginMask { url, .. } => url,
        DisplayItem::Image { clip, url, .. } => {
            if let Some(clip) = clip {
                *clip = sanitize_rect(*clip)?;
            }
            url
        }
        DisplayItem::BackgroundImage { tile_rect, url, .. } => {
            *tile_rect = sanitize_rect(*tile_rect)?;
            url
        }
        _ => return Some(()),
    };
    // The browser process cannot accept a resource key beyond the wire
    // URL budget. Omit that paint item instead of failing the document.
    (url.len() <= MAX_URL_BYTES).then_some(())
}

fn sanitize_control(spec: &mut ControlSpec) {
    spec.border_width = sanitize_edges(spec.border_width);
    spec.border_radius = nonnegative(spec.border_radius);
    spec.padding = sanitize_edges(spec.padding);
    sanitize_font(&mut spec.font);
    spec.icon_width = nonnegative(spec.icon_width);
    spec.icon_height = nonnegative(spec.icon_height);
}

fn sanitize_font(font: &mut FontSpec) {
    font.size = finite_or(font.size, 16.0).clamp(0.0, 768.0);
    font.weight = font.weight.clamp(1, 1000);
    font.letter_spacing = finite_or(font.letter_spacing, 0.0).clamp(-768.0, 768.0);
    font.word_spacing = finite_or(font.word_spacing, 0.0).clamp(-768.0, 768.0);
}

/// Keeps a run's glyphs shared when sanitizing changes none of them, as for the runs layout
/// produces, so presenting a layout copies no glyph lists.
fn sanitize_glyphs(glyphs: &mut Arc<[PositionedGlyph]>) {
    if glyphs
        .iter()
        .all(|glyph| sanitize_glyph(*glyph).as_ref() == Some(glyph))
    {
        return;
    }
    *glyphs = glyphs.iter().copied().filter_map(sanitize_glyph).collect();
}

fn sanitize_glyph(mut glyph: PositionedGlyph) -> Option<PositionedGlyph> {
    if ![glyph.x, glyph.y, glyph.width, glyph.height]
        .into_iter()
        .all(f32::is_finite)
    {
        return None;
    }
    glyph.x = coordinate(glyph.x);
    glyph.y = coordinate(glyph.y);
    glyph.width = nonnegative(glyph.width);
    glyph.height = nonnegative(glyph.height);
    Some(glyph)
}

fn sanitize_rect(mut rect: RectF) -> Option<RectF> {
    if ![rect.x, rect.y, rect.width, rect.height]
        .into_iter()
        .all(f32::is_finite)
    {
        return None;
    }
    rect.x = coordinate(rect.x);
    rect.y = coordinate(rect.y);
    rect.width = nonnegative(rect.width);
    rect.height = nonnegative(rect.height);
    Some(rect)
}

fn item_rect(item: &DisplayItem) -> Option<RectF> {
    match item {
        DisplayItem::NodeBoundary { .. }
        | DisplayItem::PaintBoundary { .. }
        | DisplayItem::EmbeddedFrame { .. } => None,
        DisplayItem::BeginClip { bounds }
        | DisplayItem::EndClip { bounds }
        | DisplayItem::BeginOpacity { bounds, .. }
        | DisplayItem::BeginMask { bounds, .. }
        | DisplayItem::BeginCssMask { bounds, .. }
        | DisplayItem::EndMask { bounds }
        | DisplayItem::EndOpacity { bounds } => Some(*bounds),
        DisplayItem::BeginTransform { bounds, .. } | DisplayItem::EndTransform { bounds } => {
            Some(*bounds)
        }
        DisplayItem::SolidRect { rect, .. }
        | DisplayItem::BorderRect { rect, .. }
        | DisplayItem::Text { rect, .. } => Some(*rect),
        DisplayItem::Image { rect, clip, .. } => Some(clip.unwrap_or(*rect)),
        DisplayItem::BackgroundImage { clip_rect, .. }
        | DisplayItem::CssGradient { clip_rect, .. } => Some(*clip_rect),
        DisplayItem::CssBoxShadow { bounds, .. } => Some(*bounds),
        DisplayItem::Control(spec) => Some(spec.rect),
    }
}

fn retain_balanced_display_groups(items: &mut Vec<DisplayItem>) {
    let mut starts = Vec::<(GroupKind, usize)>::new();
    let mut index = 0;
    while index < items.len() {
        if let Some((begin, kind)) = group_edge(&items[index]) {
            if begin {
                starts.push((kind, index));
            } else if starts.last().is_some_and(|(start, _)| *start == kind) {
                starts.pop();
            } else {
                items.remove(index);
                continue;
            }
        }
        index += 1;
    }
    if let Some((_, first_unmatched)) = starts.first().copied() {
        items.truncate(first_unmatched);
    }
}

fn sanitize_edges(values: [f32; 4]) -> [f32; 4] {
    values.map(nonnegative)
}

fn coordinate(value: f32) -> f32 {
    value.clamp(-MAX_PRESENTATION_COORDINATE, MAX_PRESENTATION_COORDINATE)
}

fn nonnegative(value: f32) -> f32 {
    finite_or(value, 0.0).clamp(0.0, MAX_PRESENTATION_COORDINATE)
}

fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}
