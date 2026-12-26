//! Compact source storage for fused native path/shadow transactions. Pixels
//! outside the rectangle still participate as transparent source in destructive
//! Porter-Duff modes; they are never silently omitted from composition.
use super::*;

#[cfg(test)]
fn render_region(args: &[JsValue], source: &shadow::Layer) -> Option<Vec<u8>> {
    let mut output = args.get(1)?.as_bytes()?.to_vec();
    render_region_in(args, source, &mut output, true)?;
    Some(output)
}

/// Changes nothing when it returns `None`. Without `everywhere`, an operator that keeps the
/// backdrop under transparent source looks only at the pixels that the shape or shadow reaches.
pub(in crate::engine::script::canvas_host) fn render_region_in(
    args: &[JsValue],
    source: &shadow::Layer,
    destination: &mut [u8],
    everywhere: bool,
) -> Option<()> {
    let options = Options::read(args)?;
    if !options.fits(destination.len())?
        || options.opaque && destination.chunks_exact(4).any(|pixel| pixel[3] != 255)
    {
        return None;
    }
    // Validate geometry, transient blur budget and every option before creating
    // the mutable result. Caller-owned destination/clip/source remain untouched.
    let shadow = shadow::render_region_layer(
        &source.pixels,
        options.size,
        source.bounds,
        options.blur,
        options.offset,
        options.color,
    )?;
    let (operator, clip, opaque) = (options.operator, options.clip, options.opaque);
    let everywhere = everywhere || !operator.transparent_preserves_backdrop();
    for layer in [&shadow, source] {
        let size = options.size;
        sparse::composite_in(destination, size, layer, operator, clip, opaque, everywhere)?;
    }
    Some(())
}

#[cfg(test)]
mod tests;
