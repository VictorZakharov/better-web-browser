//! Ordered shadow/source composition in one owned host transaction.
//! The source has already received globalAlpha and filters. Shadows are drawn
//! separately, BEFORE source, with the same operator and final drawing clip.
use super::{JsValue, composite::Operator, composite_layer, shadow};
use std::borrow::Cow;

mod region;
mod sparse;
pub(super) use region::render_region_in;

pub(super) fn paint(args: &[JsValue]) -> JsValue {
    render(args, None).map_or(JsValue::Null, JsValue::Bytes)
}

pub(super) fn paint_owned(args: &mut [JsValue]) -> JsValue {
    let Some(destination) = super::owned_pixels::take(args, 1) else {
        return JsValue::Null;
    };
    render_destination(args, None, Cow::Owned(destination)).map_or(JsValue::Null, JsValue::Bytes)
}

pub(super) fn dimension(value: &JsValue) -> Option<u32> {
    let number = value.as_number()?;
    (number.is_finite() && number.fract() == 0.0 && (1.0..=16384.0).contains(&number))
        .then_some(number as u32)
}

pub(super) fn render(args: &[JsValue], source_override: Option<&[u8]>) -> Option<Vec<u8>> {
    let destination = args.get(1)?.as_bytes()?;
    render_destination(args, source_override, Cow::Borrowed(destination))
}

fn render_destination(
    args: &[JsValue],
    source_override: Option<&[u8]>,
    destination: Cow<'_, [u8]>,
) -> Option<Vec<u8>> {
    let source = source_override.or_else(|| args.get(2)?.as_bytes())?;
    let options = Options::read(args)?;
    let [width, height] = options.size;
    if !options.fits(destination.len())? || source.len() != destination.len() {
        return None;
    }
    let (operator, clip, opaque) = (options.operator, options.clip, options.opaque);
    // Shadow validates all options and its own transient allocation budget
    // before modifying the output. A decline keeps the scalar fallback atomic.
    let [offset_x, offset_y] = options.offset;
    let shadow = shadow::render_sparse_layer(
        source,
        width,
        height,
        options.blur,
        offset_x,
        offset_y,
        options.color,
    )?;
    let mut output = destination.into_owned();
    sparse::composite(&mut output, width, height, &shadow, operator, clip, opaque)?;
    composite_layer::composite_into_with_alpha(&mut output, source, operator, clip, opaque)?;
    Some(output)
}

/// The compositing and shadow options in arguments 3 to 11.
struct Options<'a> {
    operator: Operator,
    clip: Option<&'a [u8]>,
    size: [u32; 2],
    blur: f64,
    offset: [f64; 2],
    color: &'a [u8],
    opaque: bool,
}

impl<'a> Options<'a> {
    fn read(args: &'a [JsValue]) -> Option<Self> {
        let number = |index: usize| args.get(index).and_then(JsValue::as_number);
        Some(Self {
            operator: operator(args.get(3)?)?,
            clip: clip(args.get(4)?)?,
            size: size(args)?,
            blur: number(7)?,
            offset: [number(8)?, number(9)?],
            color: args.get(10).and_then(JsValue::as_bytes)?,
            opaque: is_opaque(args.get(11))?,
        })
    }

    /// Whether a bitmap of `bytes` bytes and the clip have the canvas size.
    fn fits(&self, bytes: usize) -> Option<bool> {
        let [width, height] = self.size;
        let pixels = (width as usize).checked_mul(height as usize)?;
        Some(
            pixels <= super::MAX_CANVAS_PIXELS
                && bytes == pixels.checked_mul(4)?
                && self
                    .clip
                    .is_none_or(|bits| bits.len() == pixels.div_ceil(8)),
        )
    }
}

fn operator(value: &JsValue) -> Option<Operator> {
    match value {
        JsValue::String(name) => Operator::parse(name),
        _ => None,
    }
}

/// `Some(None)` when the drawing has no clip.
fn clip(value: &JsValue) -> Option<Option<&[u8]>> {
    match value {
        JsValue::Null => Some(None),
        value => value.as_bytes().map(Some),
    }
}

fn size(args: &[JsValue]) -> Option<[u32; 2]> {
    Some([dimension(args.get(5)?)?, dimension(args.get(6)?)?])
}

fn is_opaque(value: Option<&JsValue>) -> Option<bool> {
    match value {
        None => Some(false),
        Some(JsValue::Boolean(opaque)) => Some(*opaque),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
