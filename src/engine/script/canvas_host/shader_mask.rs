//! Shared owned Canvas shader output, coverage and source-over composition.
use resvg::tiny_skia::{Paint, Pixmap, Rect, Shader, Transform};
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

pub(super) enum Samples<'a> {
    Full,
    Bytes(&'a [u8]),
    Compact(Arc<super::coverage_storage::Coverage>),
}

impl<'a> Samples<'a> {
    pub(super) fn from_argument(value: Option<&'a super::JsValue>) -> Option<Self> {
        match value? {
            super::JsValue::Null => Some(Self::Full),
            super::JsValue::Bytes(bytes) => Some(Self::Bytes(bytes)),
            _ => None,
        }
    }

    fn matches(&self, pixels: usize) -> bool {
        match self {
            Self::Full => true,
            Self::Bytes(bytes) => bytes.len() == pixels,
            Self::Compact(coverage) => coverage.len() == pixels,
        }
    }

    /// Visits the samples of `range`, which starts and ends inside the mask.
    fn visit(&self, range: Range<usize>, mut paint: impl FnMut(usize, u8)) {
        match self {
            Self::Full => range.for_each(|index| paint(index, 255)),
            Self::Bytes(bytes) => range.for_each(|index| paint(index, bytes[index])),
            Self::Compact(coverage) => coverage.runs(|start, bytes| {
                let first = range.start.clamp(start, start + bytes.len());
                let last = range.end.clamp(first, start + bytes.len());
                for index in first..last {
                    paint(index, bytes[index - start]);
                }
            }),
        }
    }
}

/// A canvas transform relative to a region's corner, or `None` when it cannot be inverted.
pub(super) fn local_transform(transform: [f64; 6], [left, top]: [i32; 2]) -> Option<Transform> {
    let [a, b, c, d, e, f] = transform.map(|v| v as f32);
    if f64::from(a) * f64::from(d) - f64::from(b) * f64::from(c) == 0.0 {
        return None;
    }
    let transform = Transform::from_row(a, b, c, d, e - left as f32, f - top as f32);
    transform.invert()?.is_finite().then_some(transform)
}

pub(super) fn render(
    width: u32,
    height: u32,
    shader: Shader<'_>,
    destination: Cow<'_, [u8]>,
    mask: Samples<'_>,
    opacity: f64,
    clip: Option<&super::raster_clip::Clip<'_>>,
) -> Option<Vec<u8>> {
    let pixels = (width as usize).checked_mul(height as usize)?;
    if pixels == 0
        || pixels > super::MAX_CANVAS_PIXELS
        || width > 16384
        || height > 16384
        || destination.len() != pixels.checked_mul(4)?
        || !mask.matches(pixels)
        || !opacity.is_finite()
        || !(0.0..=1.0).contains(&opacity)
    {
        return None;
    }
    let mut source = Pixmap::new(width, height)?;
    let paint = Paint {
        shader,
        anti_alias: false,
        force_hq_pipeline: true,
        ..Paint::default()
    };
    source.fill_rect(
        Rect::from_xywh(0.0, 0.0, width as f32, height as f32)?,
        &paint,
        Transform::identity(),
        None,
    );
    let mut output = destination.into_owned();
    super::bands::paint(&mut output, width as usize * 4, |row, band| {
        let first = row * width as usize;
        mask.visit(first..first + band.len() / 4, |index, coverage| {
            if coverage == 0 || clip.is_some_and(|clip| !clip.allows(index)) {
                return;
            }
            let color = source.pixels()[index].demultiply();
            super::solid_mask::source_over(
                &mut band[(index - first) * 4..][..4],
                [color.red(), color.green(), color.blue(), color.alpha()].map(f64::from),
                opacity * (f64::from(coverage) / 255.0),
            );
        });
    });
    Some(output)
}
