//! Compact text source and destination, with the existing Gaussian and ordered
//! compositor. No registry, retained author data or full-canvas temporary layer.
//! The bootstrap checks the actual bitmap for hidden RGB under zero alpha;
//! those pixels retain dense composition, which normalizes untouched rows.
use super::super::shadow::Layer;
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShadowRequest {
    glyph: Request,
    destination: [u32; 4],
    blur: f64,
    offset: [f64; 2],
    color: [u8; 4],
}

pub(in crate::engine::script::canvas_host) fn paint(args: &[JsValue]) -> JsValue {
    let Some(destination) = args.get(2).and_then(JsValue::as_bytes) else {
        return JsValue::Null;
    };
    finish(args, Cow::Borrowed(destination))
}

pub(in crate::engine::script::canvas_host) fn paint_owned(args: &mut [JsValue]) -> JsValue {
    let Some(destination) = super::super::owned_pixels::take(args, 2) else {
        return JsValue::Null;
    };
    finish(args, Cow::Owned(destination))
}

/// Whether painting these arguments, all but the pixels, cannot fail.
pub(in crate::engine::script::canvas_host) fn is_certain(
    args: &[JsValue],
    destination: [usize; 4],
) -> bool {
    let (Some(JsValue::String(encoded)), Some(JsValue::Array(glyphs))) = (args.get(1), args.get(3))
    else {
        return false;
    };
    let Some(clip) = super::clip(args) else {
        return false;
    };
    encoded.len() <= 4096
        && serde_json::from_str::<ShadowRequest>(encoded).is_ok_and(|request| {
            let glyph = &request.glyph;
            let [left, top, right, bottom] = glyph.region;
            glyph.operator == "source-over"
                && request.destination.map(|edge| edge as usize) == destination
                && super::admitted(glyph, glyphs, clip).is_some()
                && glyph.width <= 16384
                && glyph.height <= 16384
                && super::super::shadow::fits(
                    [right - left, bottom - top],
                    request.blur,
                    request.offset,
                )
                && super::super::shadow::stays_inside(
                    [glyph.width, glyph.height],
                    glyph.region,
                    request.blur,
                    request.offset,
                    request.destination,
                )
        })
}

fn finish(args: &[JsValue], destination: Cow<'_, [u8]>) -> JsValue {
    let result = (|| {
        let JsValue::String(encoded) = args.get(1)? else {
            return None;
        };
        if encoded.len() > 4096 {
            return None;
        }
        let request: ShadowRequest = serde_json::from_str(encoded).ok()?;
        let JsValue::Array(glyphs) = args.get(3)? else {
            return None;
        };
        let clip = match args.get(4)? {
            JsValue::Null => None,
            value => Some(value.as_bytes()?),
        };
        render(request, destination, glyphs, clip)
    })();
    result.map_or(JsValue::Null, JsValue::Bytes)
}

fn render(
    mut request: ShadowRequest,
    destination: Cow<'_, [u8]>,
    glyphs: &[JsValue],
    clip: Option<&[u8]>,
) -> Option<Vec<u8>> {
    let operator = Operator::parse(&request.glyph.operator)?;
    if !operator.transparent_preserves_backdrop() {
        return None;
    }
    let frame = Frame::admitted(&request, &destination, clip)?;
    let opaque = request.glyph.opaque;
    let [source, shadow] = layers(&mut request, glyphs)?;
    // A caller may overestimate the affected rectangle, but not truncate a
    // source or translated/blurred shadow. Decline before mutating any output.
    if !frame.contains(&source) || !frame.contains(&shadow) {
        return None;
    }
    let mut output = destination.into_owned();
    for layer in [&shadow, &source] {
        frame.compose(&mut output, layer, operator, opaque);
    }
    Some(output)
}

/// The source glyphs and their shadow, each on transparent pixels.
fn layers(request: &mut ShadowRequest, glyphs: &[JsValue]) -> Option<[Layer; 2]> {
    let source_bounds = request.glyph.region;
    let source_width = source_bounds[2].checked_sub(source_bounds[0])? as usize;
    let source_height = source_bounds[3].checked_sub(source_bounds[1])? as usize;
    let source_bytes = source_width.checked_mul(source_height)?.checked_mul(4)?;
    if source_bytes > MAX_CANVAS_PIXELS * 4 {
        return None;
    }
    // Global alpha belongs to the source before generating the shadow. Clipping
    // and the final operator must not affect that intermediate glyph coverage.
    request.glyph.opaque = false;
    request.glyph.operator = "source-over".into();
    let source = Layer {
        bounds: source_bounds,
        pixels: render_destination(
            &request.glyph,
            Cow::Owned(vec![0; source_bytes]),
            glyphs,
            None,
        )?,
    };
    let shadow = super::super::shadow::render_region_layer(
        &source.pixels,
        [request.glyph.width, request.glyph.height],
        source.bounds,
        request.blur,
        request.offset,
        &request.color,
    )?;
    Some([source, shadow])
}

/// The part of the canvas that the caller passed, with the canvas-wide clip.
struct Frame<'a> {
    canvas_width: usize,
    bounds: [u32; 4],
    clip: Option<&'a [u8]>,
}

impl<'a> Frame<'a> {
    fn admitted(
        request: &ShadowRequest,
        destination: &[u8],
        clip: Option<&'a [u8]>,
    ) -> Option<Self> {
        let [width, height] = [request.glyph.width, request.glyph.height];
        let [left, top, right, bottom] = request.destination;
        let pixels = (width as usize).checked_mul(height as usize)?;
        let region_width = right.checked_sub(left)? as usize;
        let region_height = bottom.checked_sub(top)? as usize;
        let inside = left < right && top < bottom && right <= width && bottom <= height;
        if !inside
            || pixels > MAX_CANVAS_PIXELS
            || destination.len() != region_width.checked_mul(region_height)?.checked_mul(4)?
            || clip.is_some_and(|bits| bits.len() != pixels.div_ceil(8))
            || request.glyph.opaque && destination.chunks_exact(4).any(|p| p[3] != 255)
        {
            return None;
        }
        Some(Self {
            canvas_width: width as usize,
            bounds: request.destination,
            clip,
        })
    }

    /// An empty layer is inside every frame.
    fn contains(&self, layer: &Layer) -> bool {
        let [left, top, right, bottom] = self.bounds;
        let [l, t, r, b] = layer.bounds;
        l >= r || t >= b || (l >= left && t >= top && r <= right && b <= bottom)
    }

    #[inline]
    fn admits(&self, x: u32, y: u32) -> bool {
        let index = y as usize * self.canvas_width + x as usize;
        self.clip
            .is_none_or(|bits| bits[index / 8] & (1 << (index % 8)) != 0)
    }

    fn compose(&self, output: &mut [u8], layer: &Layer, operator: Operator, opaque: bool) {
        let [left, top, right, bottom] = self.bounds;
        let region_width = (right - left) as usize;
        for y in top..bottom {
            for x in left..right {
                if !self.admits(x, y) {
                    continue;
                }
                let color = layer_color(layer, x, y);
                let i = ((y - top) as usize * region_width + (x - left) as usize) * 4;
                // Transparent paint leaves a visible pixel as it is. Most of a word's box is that.
                if color[3] == 0.0 && operator == Operator::SourceOver && output[i + 3] != 0 {
                    continue;
                }
                operator.pixel_with_alpha(&mut output[i..i + 4], color, 1.0, opaque);
            }
        }
    }
}

#[inline]
fn layer_color(layer: &Layer, x: u32, y: u32) -> [f64; 4] {
    let [l, t, r, b] = layer.bounds;
    if x < l || x >= r || y < t || y >= b {
        return [0.0; 4];
    }
    let i = ((y - t) as usize * (r - l) as usize + (x - l) as usize) * 4;
    std::array::from_fn(|c| f64::from(layer.pixels[i + c]))
}

#[cfg(test)]
mod tests;
