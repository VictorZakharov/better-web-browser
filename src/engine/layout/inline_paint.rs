use super::inline_truncate::{LinePlacement, LineSlot};
use super::*;

mod atomic;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    /// Paints a line at its band's left edge, and returns the bottom of the line.
    pub(super) fn paint_line(
        &mut self,
        line: &[MeasuredAtom<'_>],
        y: f32,
        placement: &LinePlacement,
    ) -> f32 {
        let LinePlacement {
            x,
            available: width,
            format,
            height: line_height,
            ..
        } = *placement;
        let fragments = std::sync::Arc::make_mut(&mut self.output.fragments);
        fragments.next_line += 1;
        let line_id = fragments.next_line;
        let line_width = self.line_ink_width(line, placement);
        // CSS 2.1 §9.4.2: a line holding only empty, undecorated inline boxes is
        // treated as zero-height; its boxes still get positions.
        // A line ended by `<br>` keeps its height, as in browsers' empty editor paragraphs.
        let phantom = !format.broken
            && !line.is_empty()
            && line.iter().all(|measured| is_phantom(measured.atom));
        let mut cursor_x = aligned_start(format.align, x, width - line_width);
        let justified = if format.justify && !placement.forced_end {
            justification(line, width - line_width)
        } else {
            None
        };
        let gap = |index: usize| match justified {
            Some(extra) if index > 0 && is_justification_opportunity(line[index].atom) => extra,
            _ => 0.0,
        };
        let placed = self.baseline_line(line, format.strut);
        for (index, measured) in line.iter().enumerate() {
            cursor_x += gap(index);
            let (top, height) = match placed {
                Some(placed) => (
                    y + self.baseline_top(measured, format.strut, placed),
                    measured.height,
                ),
                None => (y, line_height),
            };
            self.paint_atom(measured, cursor_x, top, height, width, line_id);
            cursor_x += measured.width;
        }
        if phantom {
            y
        } else {
            y + placed.map_or(line_height, |placed| placed.height)
        }
    }

    /// The width that alignment sees: spaces hanging at the end of the line do not count, unless
    /// the line was ended by force and they fit in it.
    fn line_ink_width(&mut self, line: &[MeasuredAtom<'_>], placement: &LinePlacement) -> f32 {
        let hanging = line
            .last()
            .map(|item| self.hanging_space_width(item.atom))
            .unwrap_or(0.0);
        let hanging = if placement.forced_end && placement.width <= placement.available {
            0.0
        } else {
            hanging
        };
        (placement.width - hanging).max(0.0)
    }

    pub(super) fn paint_atom(
        &mut self,
        measured: &MeasuredAtom<'_>,
        x: f32,
        y: f32,
        line_height: f32,
        containing_width: f32,
        line_id: u64,
    ) {
        self.record_atom_fragments(measured, x, y, line_height, line_id);
        let atom_y = y + (line_height - measured.height).max(0.0) / 2.0;
        match measured.atom {
            InlineAtom::BlockBox { node, height_basis } => {
                self.layout_block(
                    node,
                    x,
                    atom_y,
                    containing_width,
                    *height_basis,
                    Some(UsedInlineSize {
                        outer: measured.width,
                        percentage_basis: containing_width,
                    }),
                );
            }
            InlineAtom::Text { .. } => {
                self.paint_text_atom(measured, x, y, line_height, None);
            }
            InlineAtom::Image { .. } => self.paint_image_atom(measured.atom, x, atom_y),
            InlineAtom::Control { .. } => self.paint_control_atom(measured.atom, x, atom_y),
            InlineAtom::InlineBox {
                children,
                style,
                node_id,
            } => {
                self.paint_inline_box(
                    measured,
                    (style, children, *node_id),
                    LineSlot {
                        x,
                        y,
                        line_height,
                        containing_width,
                        line_id,
                    },
                    None,
                );
            }
            InlineAtom::Placeholder {
                node_id,
                resize_box,
                ..
            } => {
                if let Some(node_id) = node_id {
                    self.output.resize_boxes.insert(*node_id, *resize_box);
                    self.output.node_bounds.insert(
                        *node_id,
                        RectF {
                            x,
                            y: atom_y,
                            width: measured.width,
                            height: measured.height,
                        },
                    );
                }
            }
            InlineAtom::Float { .. } | InlineAtom::Break => {}
        }
    }
}

/// Where a line's content starts when `free` space is left in its band.
pub(super) fn aligned_start(align: TextAlign, x: f32, free: f32) -> f32 {
    match align {
        TextAlign::Start | TextAlign::Left | TextAlign::Justify => x,
        TextAlign::Center => x + (free / 2.0).max(0.0),
        TextAlign::End | TextAlign::Right => x + free.max(0.0),
    }
}

/// Collapsible white space, or an inline box with no content and no margins, padding or
/// borders. A line of only these is empty (CSS 2.1 §9.4.2; CSS Text 3 §4.1.2 removes
/// collapsible spaces at the start and end of a line).
fn is_phantom(atom: &InlineAtom) -> bool {
    match atom {
        InlineAtom::Text {
            text,
            preserve_space: false,
            ..
        } => text
            .chars()
            .all(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}')),
        InlineAtom::InlineBox {
            children, style, ..
        } => {
            style.padding == Edges::ZERO
                && style.border_width == Edges::ZERO
                && [&style.margin.left, &style.margin.right]
                    .iter()
                    .all(|margin| matches!(margin, Length::Auto | Length::Px(0.0)))
                && children.iter().all(is_phantom)
        }
        _ => false,
    }
}

/// The space added at each word separator of a soft-wrapped justified line. Collapsible
/// spaces between words are the justification opportunities: each text atom after the
/// first that begins with one. https://drafts.csswg.org/css-text-3/#justify-algos
fn justification(line: &[MeasuredAtom<'_>], free_space: f32) -> Option<f32> {
    if free_space <= 0.0 {
        return None;
    }
    let opportunities = line
        .iter()
        .skip(1)
        .filter(|measured| is_justification_opportunity(measured.atom))
        .count();
    (opportunities > 0).then(|| free_space / opportunities as f32)
}

fn is_justification_opportunity(atom: &InlineAtom) -> bool {
    matches!(atom, InlineAtom::Text { text, preserve_space: false, .. } if text.starts_with(' '))
}
