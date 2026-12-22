use super::Page;
use crate::engine::DecodedImage;
use crate::engine::dom::{Dom, NodeId, NodeRef};
use crate::limits::MAX_PRESENTED_IMAGES;
use std::collections::HashMap;
mod publication;

const MEDIA_FRAME_KEY_PREFIX: &str = "breeze-internal:media-frame:";
pub(crate) const MEDIA_VIDEO_PLACEHOLDER: &str = "breeze-internal:media-placeholder";

pub(super) fn install_placeholder(dom: &Dom, images: &mut HashMap<String, DecodedImage>) {
    if dom.elements_named("video").next().is_some() {
        let _ = install_initial_decoded_image(
            images,
            MEDIA_VIDEO_PLACEHOLDER.into(),
            DecodedImage {
                width: 1,
                height: 1,
                bgra: vec![0, 0, 0, 255].into(),
            },
        );
    }
}

pub(super) fn install_initial_decoded_image(
    images: &mut HashMap<String, DecodedImage>,
    key: String,
    image: DecodedImage,
) -> Result<(), String> {
    install_with_budget(
        images,
        key,
        image,
        crate::renderer_budget::current().decoded_image_bytes(),
    )
}

/// Whether an image of `bytes` could be installed, for callers that produce it on demand.
pub(super) fn admit_decoded_image(
    images: &HashMap<String, DecodedImage>,
    key: &str,
    bytes: usize,
) -> Result<(), String> {
    let limit = crate::renderer_budget::current().decoded_image_bytes();
    admit_with_budget(images, key, bytes, limit)
}

fn install_with_budget(
    images: &mut HashMap<String, DecodedImage>,
    key: String,
    image: DecodedImage,
    byte_limit: usize,
) -> Result<(), String> {
    admit_with_budget(images, &key, image.bgra.len(), byte_limit)?;
    images.insert(key, image);
    Ok(())
}

/// Gradients, shadows, masks and filtered images that the document derives for its own painting.
/// They have an allowance of their own, as large as the one for content, so that decoration
/// never displaces a picture or an animated canvas.
fn is_generated(key: &str) -> bool {
    key.starts_with("breeze-css-")
}

fn admit_with_budget(
    images: &HashMap<String, DecodedImage>,
    key: &str,
    bytes: usize,
    byte_limit: usize,
) -> Result<(), String> {
    if !images.contains_key(key) && images.len() >= MAX_PRESENTED_IMAGES {
        return Err(format!(
            "decoded image count exceeds the {MAX_PRESENTED_IMAGES}-image document limit"
        ));
    }
    let retained_bytes = images
        .iter()
        .filter(|(existing, _)| {
            existing.as_str() != key && is_generated(existing) == is_generated(key)
        })
        .try_fold(0_usize, |total, (_, image)| {
            total.checked_add(image.bgra.len())
        })
        .ok_or_else(|| "decoded image byte count overflow".to_string())?;
    if !fits_decoded_image_budget(retained_bytes, bytes, byte_limit) {
        return Err(format!(
            "decoded images exceed the {byte_limit}-byte document limit"
        ));
    }
    Ok(())
}

fn fits_decoded_image_budget(
    retained_bytes: usize,
    incoming_bytes: usize,
    byte_limit: usize,
) -> bool {
    retained_bytes
        .checked_add(incoming_bytes)
        .is_some_and(|total| total <= byte_limit)
}

pub(super) fn image_url(page: &Page, node: &NodeRef) -> Option<String> {
    (node.tag_name() == Some("video")).then(|| {
        let frame = frame_key(node.id());
        if !page.hidden_media_video.contains(&node.id()) && page.images.contains_key(&frame) {
            frame
        } else {
            MEDIA_VIDEO_PLACEHOLDER.into()
        }
    })
}

impl Page {
    /// Deselected in-band video is not presented, even while the decoder and
    /// synchronized audio clock continue advancing.
    pub fn select_media_video_track(&mut self, node: NodeId, selected: bool) -> bool {
        if selected {
            self.hidden_media_video.remove(&node)
        } else {
            self.hidden_media_video.insert(node)
        }
    }

    pub(super) fn install_decoded_image(
        &mut self,
        url: String,
        image: DecodedImage,
    ) -> Result<(), String> {
        install_initial_decoded_image(&mut self.images, url, image)
    }

    /// Replaces the current decoded frame for one video element after validating engine limits.
    pub fn install_media_frame(
        &mut self,
        node: NodeId,
        image: DecodedImage,
    ) -> Result<String, String> {
        let pixels = u64::from(image.width)
            .checked_mul(u64::from(image.height))
            .ok_or_else(|| "media frame pixel count overflow".to_string())?;
        let expected = pixels
            .checked_mul(4)
            .ok_or_else(|| "media frame byte count overflow".to_string())?;
        if image.width == 0
            || image.height == 0
            || image.width > crate::limits::MAX_MEDIA_DIMENSION
            || image.height > crate::limits::MAX_MEDIA_DIMENSION
            || expected > crate::limits::MAX_MEDIA_DECODED_FRAME_BYTES as u64
            || image.bgra.len() as u64 != expected
        {
            return Err("invalid decoded media frame".into());
        }
        let key = frame_key(node);
        let existing = self
            .images
            .keys()
            .filter(|key| key.starts_with(MEDIA_FRAME_KEY_PREFIX))
            .count();
        if !self.images.contains_key(&key) && existing >= crate::limits::MAX_MEDIA_SESSIONS_PER_TAB
        {
            return Err("media frame session budget exhausted".into());
        }
        self.install_decoded_image(key.clone(), image)?;
        Ok(key)
    }
}

fn frame_key(node: NodeId) -> String {
    format!("{MEDIA_FRAME_KEY_PREFIX}{:032x}", node.to_wire())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer_budget::RendererBudget;
    use std::sync::Arc;

    fn image(bytes: usize) -> DecodedImage {
        DecodedImage {
            width: 1,
            height: 1,
            bgra: vec![0; bytes].into(),
        }
    }

    #[test]
    fn decoded_image_admission_counts_replacements_against_the_aggregate_budget() {
        let mut images = HashMap::from([("icon".to_string(), image(4))]);
        install_initial_decoded_image(&mut images, "icon".into(), image(8)).unwrap();
        assert_eq!(images["icon"].bgra.len(), 8);

        for profile in [RendererBudget::Standard, RendererBudget::Graphics] {
            let limit = profile.decoded_image_bytes();
            assert!(fits_decoded_image_budget(limit - 8, 8, limit));
            assert!(!fits_decoded_image_budget(limit - 8, 9, limit));
            assert!(!fits_decoded_image_budget(usize::MAX, 1, limit));
        }
        // A newly revealed HiDPI Canvas may coexist with its decoded SVG,
        // other canvases and CSS paint snapshots. The user-selected graphics
        // allowance admits that bounded overlap; standard remains unchanged.
        let retained = RendererBudget::Standard.decoded_image_bytes();
        assert!(!fits_decoded_image_budget(
            retained,
            6 * 1024 * 1024,
            RendererBudget::Standard.decoded_image_bytes()
        ));
        assert!(fits_decoded_image_budget(
            retained,
            6 * 1024 * 1024,
            RendererBudget::Graphics.decoded_image_bytes()
        ));
    }

    #[test]
    fn decoration_and_content_do_not_displace_each_other() {
        let mut images = HashMap::from([("photo".to_string(), image(8))]);
        let generated = "breeze-css-paint:shadow";
        install_with_budget(&mut images, generated.into(), image(8), 12).unwrap();
        install_with_budget(&mut images, "canvas".into(), image(4), 12).unwrap();
        let filtered = "breeze-css-filter:invert=1|photo";
        assert!(install_with_budget(&mut images, filtered.into(), image(8), 12).is_err());
        assert!(install_with_budget(&mut images, "late".into(), image(4), 12).is_err());
    }

    #[test]
    fn failed_admission_preserves_previous_pixels_and_replacements_release_the_old_charge() {
        let mut images = HashMap::from([("a".into(), image(8)), ("b".into(), image(4))]);
        let previous = images["a"].bgra.clone();
        let error = install_with_budget(&mut images, "a".into(), image(9), 12).unwrap_err();
        assert!(error.contains("12-byte document limit"));
        assert!(Arc::ptr_eq(&previous, &images["a"].bgra));
        assert!(install_with_budget(&mut images, "c".into(), image(1), 12).is_err());
        assert!(!images.contains_key("c"));
        install_with_budget(&mut images, "a".into(), image(4), 12).unwrap();
        install_with_budget(&mut images, "c".into(), image(4), 12).unwrap();
        assert_eq!(
            images.values().map(|image| image.bgra.len()).sum::<usize>(),
            12
        );
    }

    #[test]
    fn decoded_image_clones_share_immutable_pixels() {
        let image = image(4);
        let clone = image.clone();
        assert!(Arc::ptr_eq(&image.bgra, &clone.bgra));
    }

    #[test]
    fn deselected_video_uses_placeholder_without_discarding_decoded_frame() {
        let mut page = Page::parse("<video></video>", "https://example.com/");
        let video = page.dom.elements_named("video").next().unwrap();
        let key = page.install_media_frame(video.id(), image(4)).unwrap();
        assert_eq!(image_url(&page, &video).as_deref(), Some(key.as_str()));
        assert!(page.select_media_video_track(video.id(), false));
        assert_eq!(
            image_url(&page, &video).as_deref(),
            Some(MEDIA_VIDEO_PLACEHOLDER)
        );
        assert!(page.images.contains_key(&key));
        assert!(!page.select_media_video_track(video.id(), false));
        assert!(page.select_media_video_track(video.id(), true));
        assert_eq!(image_url(&page, &video).as_deref(), Some(key.as_str()));
    }
}
