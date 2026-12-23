//! Underline segments for one text run.
//! https://drafts.csswg.org/css-text-decor-3/#text-decoration-style-property
use super::*;
use crate::engine::css::DecorationStyle;

/// Longer lines repeat their pattern less often instead of growing the display list.
const MAX_SEGMENTS: f32 = 512.0;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(super) fn paint_underline(&mut self, line: RectF, color: Color, owner: Option<NodeId>) {
        let decoration = owner
            .and_then(|owner| self.styles.styles.get(&owner))
            .map(|style| style.text_decoration)
            .unwrap_or_default();
        let color = decoration.color.unwrap_or(color);
        let thickness = line.height;
        let (on, off, radius) = match decoration.style {
            DecorationStyle::Dashed => (thickness * 3.0, thickness * 2.0, 0.0),
            DecorationStyle::Dotted => (thickness, thickness, thickness / 2.0),
            DecorationStyle::Solid | DecorationStyle::Double | DecorationStyle::Wavy => {
                self.output.items.push(DisplayItem::SolidRect {
                    rect: line,
                    color,
                    radius: 0.0,
                });
                return;
            }
        };
        // Stretch the gaps so that the line starts and ends with a full segment.
        let gaps = ((line.width - on) / (on + off))
            .round()
            .clamp(0.0, MAX_SEGMENTS);
        let step = if gaps > 0.0 {
            (line.width - on) / gaps
        } else {
            0.0
        };
        for index in 0..=gaps as usize {
            self.output.items.push(DisplayItem::SolidRect {
                rect: RectF {
                    x: line.x + step * index as f32,
                    width: on.min(line.width),
                    ..line
                },
                color,
                radius,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::engine::layout::test_support::FixedMeasurer;
    use crate::engine::layout::*;

    #[test]
    fn dashed_underlines_span_the_run_with_gaps_in_their_own_color() {
        let page = Page::parse(
            "<style>body{margin:0}p{text-decoration:underline dashed #0000ff}</style>\
             <p>underlined text</p>",
            "https://example.test/",
        );
        let output = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
        let text = output
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::Text { rect, .. } => Some(*rect),
                _ => None,
            })
            .collect::<Vec<_>>();
        let dashes = output
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::SolidRect { rect, color, .. } if *color == Color::rgb(0, 0, 255) => {
                    Some(*rect)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(dashes.len() > 3 * text.len(), "{dashes:?}");
        assert_eq!(dashes[0].x, text[0].x);
        let end = text.last().unwrap().right();
        assert!((dashes.last().unwrap().right() - end).abs() < 0.01);
        assert!(dashes[0].right() < dashes[1].x);
    }
}
