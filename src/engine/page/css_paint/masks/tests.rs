use super::*;
#[test]
fn source_over_alpha_is_color_independent_and_bounded() {
    assert_eq!(MaskComposite::Add.combine(0, 128), 128);
    assert_eq!(MaskComposite::Add.combine(128, 128), 192);
    assert_eq!(MaskComposite::Add.combine(255, 0), 255);
    assert_eq!(MaskComposite::Add.combine(255, 255), 255);
}
#[test]
fn empty_or_missing_layers_produce_transparent_masks() {
    let item = DisplayItem::BeginCssMask {
        bounds: RectF {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        },
        layers: vec![],
        operators: vec![],
        outline: None,
    };
    let image = raster(&item, 10, 10, &HashMap::new()).unwrap();
    assert!(image.bgra.iter().all(|v| *v == 0));
}

fn bounds() -> RectF {
    RectF {
        x: 0.0,
        y: 0.0,
        width: 2.0,
        height: 1.0,
    }
}
fn source(alpha: [u8; 2]) -> DecodedImage {
    DecodedImage {
        width: 2,
        height: 1,
        bgra: vec![0, 0, 0, alpha[0], 0, 0, 0, alpha[1]].into(),
    }
}
#[test]
fn url_masks_use_alpha_tile_geometry_and_resource_identity() {
    let tile = bounds();
    let item = DisplayItem::BeginCssMask {
        bounds: tile,
        layers: vec![DisplayItem::BackgroundImage {
            pixelated: false,
            clip_rect: tile,
            tile_rect: tile,
            url: "mask.png".into(),
            repeat_x: false,
            repeat_y: false,
        }],
        operators: vec![],
        outline: None,
    };
    let mut images = HashMap::from([("mask.png".into(), source([0, 128]))]);
    let first = key(&item, &images).unwrap();
    assert_eq!(
        raster(&item, 2, 1, &images).unwrap().bgra.as_ref(),
        [0, 0, 0, 0, 128, 128, 128, 128]
    );
    images.insert("mask.png".into(), source([255, 255]));
    assert_ne!(first, key(&item, &images).unwrap());
    let mut moved = item.clone();
    crate::engine::layout::translate_display_items(std::slice::from_mut(&mut moved), 40.0, 30.0);
    assert_eq!(key(&item, &images), key(&moved, &images));
    let clip = RectF { width: 4.0, ..tile };
    assert_eq!(
        sample(&images["mask.png"], clip, tile, [3.0, 0.5], false, false),
        0
    );
    assert_eq!(
        sample(&images["mask.png"], clip, tile, [3.0, 0.5], true, false),
        255
    );
}
#[test]
fn gradients_mask_children_and_cache_repreparation_is_idempotent() {
    let mut page = Page::parse(
        "<style>body{margin:0}div{width:10px;height:10px;background:red;mask-image:linear-gradient(black 50%,transparent)}</style><div></div>",
        "https://example.test/",
    );
    let mut layout = crate::engine::layout::layout_page(
        &page,
        100.0,
        100.0,
        &mut crate::engine::layout::test_support::FixedMeasurer,
    );
    page.prepare_css_images(&mut layout);
    let url = layout
        .items
        .iter()
        .find_map(|i| match i {
            DisplayItem::BeginMask { url, .. } => Some(url.clone()),
            _ => None,
        })
        .unwrap();
    let pixels = page.images[&url].bgra.clone();
    assert_eq!(pixels[3], 255);
    assert!(pixels[(9 * 10) * 4 + 3] < 40);
    page.prepare_css_images(&mut layout);
    assert!(Arc::ptr_eq(&pixels, &page.images[&url].bgra));
}

#[test]
fn intersecting_layers_keep_only_their_common_coverage() {
    let solid = |x: f32, width: f32| DisplayItem::SolidRect {
        rect: RectF {
            x,
            y: 0.0,
            width,
            height: 10.0,
        },
        color: crate::engine::css::Color::rgb(0, 0, 0),
        radius: 0.0,
    };
    let bounds = RectF {
        x: 0.0,
        y: 0.0,
        width: 10.0,
        height: 10.0,
    };
    let alpha = |operator| {
        let item = DisplayItem::BeginCssMask {
            bounds,
            layers: vec![
                solid(0.0, 10.0),
                DisplayItem::SolidRect {
                    rect: bounds,
                    color: crate::engine::css::Color::TRANSPARENT,
                    radius: 0.0,
                },
            ],
            // The bottom layer's operator is ignored.
            operators: vec![MaskComposite::Intersect, operator],
            outline: None,
        };
        raster(&item, 10, 10, &HashMap::new()).unwrap().bgra[3]
    };
    assert_eq!(alpha(MaskComposite::Add), 255);
    assert_eq!(alpha(MaskComposite::Intersect), 0);
    assert_eq!(alpha(MaskComposite::Exclude), 255);
}

#[test]
fn polygon_outlines_cover_their_inside_and_cache_by_relative_geometry() {
    let item = |offset: f32| DisplayItem::BeginCssMask {
        bounds: RectF {
            x: offset,
            y: offset,
            width: 20.0,
            height: 20.0,
        },
        layers: vec![],
        operators: vec![],
        outline: Some(ClipOutline {
            even_odd: false,
            points: [
                [10.0, 0.0],
                [20.0, 0.0],
                [20.0, 20.0],
                [0.0, 20.0],
                [0.0, 10.0],
            ]
            .map(|[x, y]| [x + offset, y + offset])
            .to_vec(),
        }),
    };
    let image = raster(&item(0.0), 40, 40, &HashMap::new()).unwrap();
    let alpha = |x: usize, y: usize| image.bgra[(y * 40 + x) * 4 + 3];
    assert_eq!(alpha(2, 2), 0);
    assert_eq!(alpha(38, 2), 255);
    assert_eq!(alpha(20, 30), 255);
    assert!((64..192).contains(&alpha(10, 9)), "{}", alpha(10, 9));
    let images = HashMap::new();
    assert_eq!(key(&item(0.0), &images), key(&item(300.0), &images));
}
