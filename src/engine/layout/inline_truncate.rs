//! Clamp-aware line flushing and ordinary inline-box placement.
//! Elision affects child paint, never the original box geometry.

use super::inline_layout::LineFormat;
use super::*;

// Separate intrinsic and final line computations may round the same advance to
// adjacent floats. CSS lengths are effectively quantized more coarsely than this;
// do not insert an ellipsis for a sub-1/64px bookkeeping discrepancy.
const TEXT_OVERFLOW_ROUNDING_TOLERANCE: f32 = 1.0 / 64.0;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    /// Paints one accumulated line, applying the clamp budget and the
    /// single-line overflow marker. Suppressed lines return `y` unchanged so
    /// following siblings settle on the clamped box size.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn flush_line(
        &mut self,
        line: &mut Vec<MeasuredAtom<'_>>,
        line_x: f32,
        y: f32,
        available: f32,
        format: LineFormat,
        line_width: f32,
        line_height: f32,
        forced_end: bool,
        policy: &TruncationPolicy,
        clamp: &mut Option<ClampState>,
        more: bool,
    ) -> f32 {
        if line.is_empty() {
            // Blank lines from interior breaks keep their spacing, but a spent
            // clamp budget suppresses them like any later line.
            if let Some(state) = clamp.as_mut() {
                if state.finished || policy.max_lines.is_some_and(|max| state.lines_used >= max) {
                    state.finished = true;
                    return y;
                }
                let y = self.paint_line(
                    line,
                    line_x,
                    y,
                    available,
                    format,
                    line_width,
                    line_height,
                    forced_end,
                );
                state.lines_used += 1;
                return y;
            }
            return self.paint_line(
                line,
                line_x,
                y,
                available,
                format,
                line_width,
                line_height,
                forced_end,
            );
        }
        if let Some(state) = clamp.as_mut() {
            let max = policy.max_lines.unwrap_or(u32::MAX);
            if state.finished || state.lines_used >= max {
                state.finished = true;
                line.clear();
                return y;
            }
            if state.lines_used + 1 >= max && more {
                // Final visible line with content following: force the marker.
                if let Some(plan) = self.plan_truncated_row(line, available, available, policy) {
                    let y = self.paint_truncated_row(
                        line,
                        &plan,
                        line_x,
                        y,
                        available,
                        format.align,
                        line_height,
                    );
                    state.lines_used += 1;
                    state.finished = true;
                    line.clear();
                    return y;
                }
                // The marker cannot fit: paint untruncated (as Chrome does for
                // narrow boxes) while still spending the budget.
                let y = self.paint_line(
                    line,
                    line_x,
                    y,
                    available,
                    format,
                    line_width,
                    line_height,
                    forced_end,
                );
                state.lines_used += 1;
                state.finished = true;
                line.clear();
                return y;
            }
            let y = if policy.single_line_ellipsis
                && line_width > available + TEXT_OVERFLOW_ROUNDING_TOLERANCE
            {
                match self.plan_truncated_row(line, available, available, policy) {
                    Some(plan) => self.paint_truncated_row(
                        line,
                        &plan,
                        line_x,
                        y,
                        available,
                        format.align,
                        line_height,
                    ),
                    None => self.paint_line(
                        line,
                        line_x,
                        y,
                        available,
                        format,
                        line_width,
                        line_height,
                        forced_end,
                    ),
                }
            } else {
                self.paint_line(
                    line,
                    line_x,
                    y,
                    available,
                    format,
                    line_width,
                    line_height,
                    forced_end,
                )
            };
            state.lines_used += 1;
            line.clear();
            return y;
        }
        if policy.single_line_ellipsis && line_width > available + TEXT_OVERFLOW_ROUNDING_TOLERANCE
        {
            let y = match self.plan_truncated_row(line, available, available, policy) {
                Some(plan) => self.paint_truncated_row(
                    line,
                    &plan,
                    line_x,
                    y,
                    available,
                    format.align,
                    line_height,
                ),
                None => self.paint_line(
                    line,
                    line_x,
                    y,
                    available,
                    format,
                    line_width,
                    line_height,
                    forced_end,
                ),
            };
            line.clear();
            return y;
        }
        let y = self.paint_line(
            line,
            line_x,
            y,
            available,
            format,
            line_width,
            line_height,
            forced_end,
        );
        line.clear();
        y
    }

    /// Preserve the full inline box and child advances. A keep list suppresses
    /// paint only; elided children still contribute source and scroll geometry.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_inline_box(
        &mut self,
        measured: &MeasuredAtom<'_>,
        style: &ComputedStyle,
        children: &[InlineAtom],
        node_id: Option<NodeId>,
        x: f32,
        y: f32,
        line_height: f32,
        containing_width: f32,
        line_id: u64,
        truncation: Option<&[(usize, AtomKeep)]>,
    ) {
        let atom_y = y + (line_height - measured.height).max(0.0) / 2.0;
        let item_start = self.output.items.len();
        let metrics = self.measure_inline_box(measured.atom, children, style, containing_width);
        let border_box_width = metrics.border_box_width;
        let kept_children_width = metrics.children_width;
        let border_x = x + metrics.margin.left;
        let border_y = if metrics.border_box_height == 0.0 && children.is_empty() {
            y + metrics.margin.top
        } else {
            atom_y + metrics.margin.top
        };
        let border_rect = RectF {
            x: border_x,
            y: border_y,
            width: border_box_width,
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
        let radius =
            resolve_border_radius(style.border_radius.clone(), border_rect, style.font_size);
        self.paint_inline_shadows(style, border_rect, radius, metrics.border, false);
        if self.emit_paint && style.visibility && style.background_color.alpha > 0 {
            self.output.items.push(DisplayItem::SolidRect {
                rect: border_rect,
                color: style.background_color,
                radius,
            });
        }
        if self.emit_paint && style.visibility {
            for (layer, image) in style.background_image.0.iter().enumerate().rev() {
                if let Some(item) =
                    self.background_paint_item(style, image, layer, border_rect, radius)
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
        self.paint_inline_shadows(style, border_rect, radius, metrics.border, true);
        if self.emit_paint
            && style.visibility
            && style.resolved_border_colors().iter().any(|c| c.alpha > 0)
            && (metrics.border.horizontal() > 0.0 || metrics.border.vertical() > 0.0)
        {
            self.output.items.push(DisplayItem::BorderRect {
                rect: border_rect,
                widths: [
                    metrics.border.top,
                    metrics.border.right,
                    metrics.border.bottom,
                    metrics.border.left,
                ],
                colors: style.resolved_border_colors(),
                radius,
            });
        }
        let content_x = border_x + metrics.border.left + metrics.padding.left;
        let content_y = border_y + metrics.border.top + metrics.padding.top;
        let content_width =
            (border_box_width - metrics.border.horizontal() - metrics.padding.horizontal())
                .max(0.0);
        let content_height =
            (metrics.border_box_height - metrics.border.vertical() - metrics.padding.vertical())
                .max(0.0);
        let mut child_x = match style.text_align.physical(style.direction) {
            TextAlign::Start | TextAlign::Left | TextAlign::Justify => content_x,
            TextAlign::Center => content_x + ((content_width - kept_children_width) / 2.0).max(0.0),
            TextAlign::End | TextAlign::Right => {
                content_x + (content_width - kept_children_width).max(0.0)
            }
        };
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
}
