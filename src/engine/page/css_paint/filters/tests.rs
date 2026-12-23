use super::*;
use crate::engine::layout::{layout_page, test_support::FixedMeasurer};

const SOURCE: &str = "https://example.test/a.png";

fn image(bgra: [u8; 4], width: u32, height: u32) -> DecodedImage {
    DecodedImage {
        width,
        height,
        bgra: bgra.repeat((width * height) as usize).into(),
    }
}

fn prepared(filter: &str, source: DecodedImage) -> (Page, LayoutOutput) {
    let mut page = Page::parse(
        &format!("<img src=a.png style='display:block;filter:{filter}'>"),
        "https://example.test/",
    );
    page.images.insert(SOURCE.into(), source);
    let layout = layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
    page.prepare_filtered_images(&layout);
    (page, layout)
}

fn derived(page: &Page) -> Vec<&DecodedImage> {
    page.images
        .iter()
        .filter(|(key, _)| is_filtered_image_key(key))
        .map(|(_, image)| image)
        .collect()
}

#[test]
fn color_functions_filter_straight_color_and_keep_coverage() {
    // Half-covered pure red. Inverting yields half-covered cyan.
    let (page, _) = prepared("invert(1)", image([0, 0, 128, 128], 4, 4));
    let images = derived(&page);
    assert_eq!(images.len(), 1);
    assert_eq!(&images[0].bgra[..4], &[128, 128, 0, 128]);
}

#[test]
fn hue_rotation_turns_the_landing_page_fire_blue() {
    let (page, _) = prepared("hue-rotate(180deg)", image([35, 118, 240, 255], 2, 2));
    let pixel = &derived(&page)[0].bgra[..4];
    assert!(pixel[0] > pixel[2] + 60, "{pixel:?}");
}

#[test]
fn shadows_take_the_pictures_shape_and_fade_out() {
    let (page, _) = prepared("drop-shadow(0 0 2px #f00)", image([255; 4], 20, 20));
    let images = derived(&page);
    let shadow = images[0];
    assert_eq!((shadow.width, shadow.height), (32, 32));
    let pixel = |x: usize| &shadow.bgra[(16 * 32 + x) * 4..][..4];
    assert_eq!(pixel(16), &[0, 0, 255, 255]);
    let edge = pixel(6)[3];
    assert!((90..=190).contains(&edge), "{edge}");
    assert!(pixel(0)[3] < 8);
    assert!(
        shadow
            .bgra
            .chunks_exact(4)
            .all(|pixel| pixel[2] <= pixel[3])
    );
}

#[test]
fn replaced_source_pixels_are_filtered_again_and_unused_results_are_retired() {
    let (mut page, layout) = prepared("invert(1)", image([255; 4], 2, 2));
    let before = derived(&page)[0].bgra.clone();
    page.prepare_filtered_images(&layout);
    assert!(std::sync::Arc::ptr_eq(&before, &derived(&page)[0].bgra));
    page.images
        .insert(SOURCE.into(), image([0, 0, 0, 255], 2, 2));
    page.prepare_filtered_images(&layout);
    assert_eq!(&derived(&page)[0].bgra[..4], &[255; 4]);
    page.prepare_filtered_images(&LayoutOutput::default());
    assert!(derived(&page).is_empty() && page.images.contains_key(SOURCE));
}

#[test]
fn oversized_sources_are_derived_at_their_painted_size() {
    let (page, _) = prepared(
        "invert(1);width:40px;height:30px",
        image([255, 255, 255, 255], 400, 300),
    );
    let images = derived(&page);
    assert_eq!((images[0].width, images[0].height), (40, 30));
    assert!(
        images[0]
            .bgra
            .chunks_exact(4)
            .all(|pixel| pixel == [0, 0, 0, 255])
    );
}
