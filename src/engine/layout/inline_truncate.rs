//! Clamp-aware line flushing and ordinary inline-box placement.
//! Elision affects child paint, never the original box geometry.

use super::inline_layout::LineFormat;
use super::inline_paint::aligned_start;
use super::*;

// Separate intrinsic and final line computations may round the same advance to
// adjacent floats. CSS lengths are effectively quantized more coarsely than this;
// do not insert an ellipsis for a sub-1/64px bookkeeping discrepancy.
const TEXT_OVERFLOW_ROUNDING_TOLERANCE: f32 = 1.0 / 64.0;

/// Where an accumulated line goes, and what it measured.
pub(super) struct LinePlacement {
    pub(super) x: f32,
    /// The width of the band between floats.
    pub(super) available: f32,
    pub(super) format: LineFormat,
    pub(super) width: f32,
    pub(super) height: f32,
    /// The line ends because its content does, not because the next atom wraps.
    pub(super) forced_end: bool,
}

/// The place of one atom on a line.
#[derive(Clone, Copy)]
pub(super) struct LineSlot {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) line_height: f32,
    pub(super) containing_width: f32,
    pub(super) line_id: u64,
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    /// Paints one accumulated line, applying the clamp budget and the
    /// single-line overflow marker. Suppressed lines return `y` unchanged so
    /// following siblings settle on the clamped box size.
    pub(super) fn flush_line(
        &mut self,
        line: &mut Vec<MeasuredAtom<'_>>,
        y: f32,
        placement: &LinePlacement,
        policy: &TruncationPolicy,
        clamp: &mut Option<ClampState>,
        more: bool,
    ) -> f32 {
        let bottom = match clamp {
            None => self.paint_overflowing_line(line, y, placement, policy),
            Some(state) => {
                let max = policy.max_lines.unwrap_or(u32::MAX);
                if state.finished || state.lines_used >= max {
                    // Blank lines from interior breaks keep their spacing, but a spent
                    // clamp budget suppresses them like any later line.
                    state.finished = true;
                    y
                } else if !line.is_empty() && state.lines_used + 1 >= max && more {
                    // Final visible line with content following: force the marker.
                    state.lines_used += 1;
                    state.finished = true;
                    self.paint_elided_line(line, y, placement, policy)
                } else {
                    state.lines_used += 1;
                    self.paint_overflowing_line(line, y, placement, policy)
                }
            }
        };
        line.clear();
        bottom
    }

    /// Paints a line, with a marker when its content overflows and the style asks for one.
    fn paint_overflowing_line(
        &mut self,
        line: &[MeasuredAtom<'_>],
        y: f32,
        placement: &LinePlacement,
        policy: &TruncationPolicy,
    ) -> f32 {
        if !line.is_empty()
            && policy.single_line_ellipsis
            && placement.width > placement.available + TEXT_OVERFLOW_ROUNDING_TOLERANCE
        {
            self.paint_elided_line(line, y, placement, policy)
        } else {
            self.paint_line(line, y, placement)
        }
    }

    /// Paints a line that ends in a marker. A marker that cannot fit is left out, as Chrome
    /// does for narrow boxes.
    fn paint_elided_line(
        &mut self,
        line: &[MeasuredAtom<'_>],
        y: f32,
        placement: &LinePlacement,
        policy: &TruncationPolicy,
    ) -> f32 {
        let available = placement.available;
        match self.plan_truncated_row(line, available, available, policy) {
            Some(plan) => self.paint_truncated_row(line, &plan, y, placement),
            None => self.paint_line(line, y, placement),
        }
    }

    /// Preserve the full inline box and child advances. A keep list suppresses
    /// paint only; elided children still contribute source and scroll geometry.
    pub(super) fn paint_inline_box(
        &mut self,
        measured: &MeasuredAtom<'_>,
        (style, children, node_id): (&ComputedStyle, &[InlineAtom], Option<NodeId>),
        slot: LineSlot,
        truncation: Option<&[(usize, AtomKeep)]>,
    ) {
        let atom_y = slot.y + (slot.line_height - measured.height).max(0.0) / 2.0;
        let item_start = self.output.items.len();
        let metrics =
            self.measure_inline_box(measured.atom, children, style, slot.containing_width);
        let border_rect = RectF {
            x: slot.x + metrics.margin.left,
            y: if metrics.border_box_height == 0.0 && children.is_empty() {
                slot.y + metrics.margin.top
            } else {
                atom_y + metrics.margin.top
            },
            width: metrics.border_box_width,
            height: metrics.border_box_height,
        };
        if let Some(node_id) = node_id {
            self.output.node_bounds.insert(node_id, border_rect);
            // Non-replaced inline elements have an empty ResizeObserver content rect.
            if style.display != Display::Inline {
                self.output.resize_boxes.insert(
                    node_id,
                    ResizeBox::from_border(
                        border_rect.width,
                        border_rect.height,
                        metrics.padding,
                        metrics.border,
                    ),
                );
            }
        }
        self.paint_inline_decoration(style, border_rect, metrics.border);
        self.paint_inline_children(
            style,
            children,
            &metrics,
            border_rect,
            slot.line_id,
            truncation,
        );
        self.wrap_filter(style, item_start);
        self.wrap_mask(style, border_rect, item_start);
        let reference = if style.transform_box.uses_content() {
            border_rect.inset(metrics.border).inset(metrics.padding)
        } else {
            border_rect
        };
        let transform = style.transform_from_reference(reference);
        if let Some(node_id) = node_id {
            self.apply_transform_matrix(node_id, transform, item_start);
        } else {
            self.apply_generated_matrix(transform, item_start);
        }
        self.wrap_opacity(item_start, style.opacity, style.opacity_track());
    }

    /// Paints the shadows, background and border of an inline box.
    fn paint_inline_decoration(
        &mut self,
        style: &ComputedStyle,
        border_rect: RectF,
        border: ResolvedEdges,
    ) {
        let radius =
            resolve_border_radius(style.border_radius.clone(), border_rect, style.font_size);
        self.paint_inline_shadows(style, border_rect, radius, border, false);
        let painted = self.emit_paint && style.visibility;
        if painted {
            self.paint_inline_background(style, border_rect, radius);
        }
        self.paint_inline_shadows(style, border_rect, radius, border, true);
        if painted
            && style.resolved_border_colors().iter().any(|c| c.alpha > 0)
            && (border.horizontal() > 0.0 || border.vertical() > 0.0)
        {
            self.output.items.push(DisplayItem::BorderRect {
                rect: border_rect,
                widths: [border.top, border.right, border.bottom, border.left],
                colors: style.resolved_border_colors(),
                radius,
            });
        }
    }

    fn paint_inline_background(&mut self, style: &ComputedStyle, border_rect: RectF, radius: f32) {
        if style.background_color.alpha > 0 {
            self.output.items.push(DisplayItem::SolidRect {
                rect: border_rect,
                color: style.background_color,
                radius,
            });
        }
        for (layer, image) in style.background_image.0.iter().enumerate().rev() {
            if let Some(item) = self.background_paint_item(style, image, layer, border_rect, radius)
            {
                background::rounded_images::push_rounded(
                    &mut self.output.items,
                    item,
                    border_rect,
                    radius,
                );
            }
        }
    }

    fn paint_inline_children(
        &mut self,
        style: &ComputedStyle,
        children: &[InlineAtom],
        metrics: &InlineBoxMetrics,
        border_rect: RectF,
        line_id: u64,
        truncation: Option<&[(usize, AtomKeep)]>,
    ) {
        let InlineBoxMetrics {
            border, padding, ..
        } = metrics;
        let content_x = border_rect.x + border.left + padding.left;
        let content_y = border_rect.y + border.top + padding.top;
        let content_width =
            (metrics.border_box_width - border.horizontal() - padding.horizontal()).max(0.0);
        let content_height =
            (metrics.border_box_height - border.vertical() - padding.vertical()).max(0.0);
        let mut child_x = aligned_start(
            style.text_align.physical(style.direction),
            content_x,
            content_width - metrics.children_width,
        );
        let mut keeps = truncation.unwrap_or_default().iter().peekable();
        for (index, child) in children.iter().enumerate() {
            if matches!(child, InlineAtom::Break) {
                continue;
            }
            let measured = self.measure_atom(child, index == 0, content_width);
            let keep = if truncation.is_none() {
                Some(&AtomKeep::Whole)
            } else if keeps.peek().is_some_and(|(i, _)| *i == index) {
                keeps.next().map(|(_, keep)| keep)
            } else {
                None
            };
            self.paint_kept_atom(
                &measured,
                keep,
                child_x,
                content_y,
                content_height.max(measured.height),
                content_width,
                line_id,
            );
            child_x += measured.width;
        }
    }
}
