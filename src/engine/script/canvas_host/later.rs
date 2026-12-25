//! Paints that may wait on the tape.
//!
//! A painter answers `Null` for what it does not support, and the script then paints another way.
//! That answer would come too late here, so only requests that are certain to be painted are
//! admitted. `canvas_later.js` checks the path's numbers, this checks the rest.
use super::composite::Operator;
use super::{
    JsValue, composite_layer, glyph_paint, gradient_mask, hidden_rgb, owned, rectangle, shadow_path,
};

/// One admitted paint and the region of the bitmap it replaces.
pub(in crate::engine::script) struct Later {
    painter: owned::Painter,
    /// The painter's argument that receives the region's pixels.
    slot: usize,
    args: Vec<JsValue>,
    operator: Operator,
    opaque: bool,
    shadow: bool,
    /// Where to remove hidden colour first, as composing a whole layer would.
    clear: Option<[usize; 4]>,
    bitmap_width: usize,
    region: [usize; 4],
}

/// Where a painter's arguments, its name first, have the clip.
pub(in crate::engine::script) fn clip_slot(name: &str) -> Option<usize> {
    Some(match name {
        "canvasPaintRectangle" => 3,
        "canvasPaintShadowPath" | "canvasPaintGlyphs" | "canvasPaintGlyphShadow" => 4,
        "canvasPaintSolidMask" | "canvasPaintGradientPath" => 5,
        "canvasPaintSolidPath" => 6,
        _ => return None,
    })
}

impl Later {
    /// `args` starts with the painter's name and has `Null` for the pixels.
    pub(in crate::engine::script) fn new(
        args: Vec<JsValue>,
        operator: &str,
        opaque: bool,
        [bitmap_width, bitmap_height]: [usize; 2],
        region: [usize; 4],
    ) -> Option<Self> {
        let [left, top, right, bottom] = region;
        let JsValue::String(name) = args.first()? else {
            return None;
        };
        let (slot, certain) = match name.as_str() {
            "canvasPaintSolidPath" => (3, true),
            "canvasPaintSolidMask" => (2, matches!(args.get(1)?, JsValue::Null)),
            "canvasPaintRectangle" => (2, rectangle::is_certain(&args)),
            "canvasPaintGradientPath" => (2, gradient_mask::is_certain(&args)),
            "canvasPaintShadowPath" => (1, shadow_path::is_certain(&args)),
            "canvasPaintGlyphs" => (2, glyph_paint::is_certain(&args, region)),
            "canvasPaintGlyphShadow" => (2, glyph_paint::shadow::is_certain(&args, region)),
            _ => return None,
        };
        let clear = match name.as_str() {
            "canvasPaintGlyphShadow" if !opaque => {
                Some(area(args.get(5)?, [bitmap_width, bitmap_height])?)
            }
            _ => None,
        };
        let inside =
            left < right && top < bottom && right <= bitmap_width && bottom <= bitmap_height;
        (certain && inside && matches!(args.get(slot)?, JsValue::Null)).then_some(())?;
        Some(Self {
            shadow: name == "canvasPaintShadowPath",
            painter: owned::painter(name)?,
            slot,
            operator: Operator::parse(operator)?,
            args,
            opaque,
            clear,
            bitmap_width,
            region,
        })
    }

    pub(in crate::engine::script) fn pixels(&self) -> usize {
        let [left, top, right, bottom] = self.region;
        (right - left) * (bottom - top)
    }

    /// Returns `None`, with no pixel changed, if the painter declined after all.
    pub(in crate::engine::script) fn paint(mut self, bitmap: &mut [u8]) -> Option<()> {
        // A shadow is placed by the whole bitmap and reaches little of it.
        if self.shadow {
            return shadow_path::paint_in(&self.args, bitmap);
        }
        if let Some(area) = self.clear {
            let clip = self.args.get(4).and_then(JsValue::as_bytes);
            hidden_rgb::clear(bitmap, self.bitmap_width, area, clip);
        }
        let [left, top, right, bottom] = self.region;
        let stride = self.bitmap_width * 4;
        let rows = bitmap.get_mut(top * stride..bottom * stride)?;
        let columns = left * 4..right * 4;
        let mut region = Vec::with_capacity(self.pixels() * 4);
        for row in rows.chunks_exact(stride) {
            region.extend_from_slice(&row[columns.clone()]);
        }
        let length = region.len();
        let over = self.operator == Operator::SourceOver;
        let backdrop = if over {
            self.args[self.slot] = JsValue::Bytes(region);
            None
        } else {
            self.args[self.slot] = JsValue::Bytes(vec![0; length]);
            Some(region)
        };
        let JsValue::Bytes(mut painted) = (self.painter)(&mut self.args) else {
            return None;
        };
        if painted.len() != length {
            return None;
        }
        if let Some(mut backdrop) = backdrop {
            composite_layer::composite_into_with_alpha(
                &mut backdrop,
                &painted,
                self.operator,
                None,
                self.opaque,
            )?;
            painted = backdrop;
        }
        let painted = painted.chunks_exact((right - left) * 4);
        for (row, painted) in rows.chunks_exact_mut(stride).zip(painted) {
            row[columns.clone()].copy_from_slice(painted);
        }
        Some(())
    }
}

/// A rectangle of a bitmap, all of it for `Null`.
fn area(value: &JsValue, [width, height]: [usize; 2]) -> Option<[usize; 4]> {
    let JsValue::Array(edges) = value else {
        return matches!(value, JsValue::Null).then_some([0, 0, width, height]);
    };
    let mut area = [0; 4];
    if edges.len() != area.len() {
        return None;
    }
    for (edge, value) in area.iter_mut().zip(edges) {
        *edge = value.as_number()? as usize;
    }
    (area[2] <= width && area[3] <= height).then_some(area)
}
