//! CSS Masking 1: mask the assembled element, not just its background color.
use super::*;
use crate::engine::css::MaskComposite;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(super) fn wrap_mask(&mut self, style: &ComputedStyle, bounds: RectF, start: usize) {
        // A single `none` is canonicalized to an empty list. `none, none` is a
        // transparent mask, not an unmasked element. Masks never change hit testing.
        if !self.emit_paint || style.mask_image.0.is_empty() || start >= self.output.items.len() {
            return;
        }
        let composites = &style.mask_composites;
        let operator =
            |layer: usize| (!composites.is_empty()).then(|| composites[layer % composites.len()]);
        let mut layers = Vec::new();
        let mut operators = Vec::new();
        for (layer, image) in style.mask_image.0.iter().enumerate().rev() {
            let operator = operator(layer).unwrap_or_default();
            let item = match self.mask_paint_item(style, image, layer, bounds) {
                Some(item) => item,
                None if operator == MaskComposite::Add => continue,
                // A layer without an image is transparent black, which still affects
                // every operator other than `add`.
                None => DisplayItem::SolidRect {
                    rect: bounds,
                    color: Color::TRANSPARENT,
                    radius: 0.0,
                },
            };
            layers.push(item);
            operators.push(operator);
        }
        self.output.items.insert(
            start,
            DisplayItem::BeginCssMask {
                bounds,
                layers,
                operators,
                outline: None,
            },
        );
        self.output.items.push(DisplayItem::EndMask { bounds });
    }
}
