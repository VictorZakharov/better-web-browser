//! Decoding and installation of the page's fetched images.
use super::*;

/// Below this many encoded bytes a picture decodes faster than a thread hands it over.
const SMALL_IMAGE_BYTES: usize = 4096;

/// Whether decoding takes long enough to be worth a thread. A few hundred bytes of SVG can ask
/// for noise and blurs over a large area.
pub(crate) fn image_decodes_slowly(bytes: &[u8]) -> bool {
    bytes.len() >= SMALL_IMAGE_BYTES
        || (looks_like_svg(bytes) && bytes.windows(7).any(|part| part == b"<filter"))
}

/// Decodes a fetched image for `Page::install_image`, on any thread.
pub(crate) fn decode_page_image(bytes: &[u8]) -> Result<DecodedImage, String> {
    if bytes.len() > MAX_IMAGE_SOURCE_BYTES {
        return Err(format!(
            "image source exceeds the {MAX_IMAGE_SOURCE_BYTES}-byte limit"
        ));
    }
    if looks_like_svg(bytes) {
        return decode_svg(bytes, "external SVG");
    }
    let image = crate::engine::image_decode::decode(
        bytes,
        crate::engine::image_decode::DecodeLimits::PAGE,
        Default::default(),
    )?;
    Ok(image.into_premultiplied_bgra())
}

impl Page {
    pub fn add_image(&mut self, url: String, bytes: &[u8]) -> Result<(), String> {
        self.install_image(url, decode_page_image(bytes))
    }

    pub(crate) fn install_image(
        &mut self,
        url: String,
        image: Result<DecodedImage, String>,
    ) -> Result<(), String> {
        // Replacement bytes cannot inherit an earlier response's readback authority.
        self.image_origin_clean.remove(&url);
        self.install_decoded_image(url, image?)
    }
}
