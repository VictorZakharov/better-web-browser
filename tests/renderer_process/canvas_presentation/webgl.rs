//! Real ANGLE rendering must work inside the AppContainer and survive presentation IPC.
use super::super::support::*;
use super::modern_images::completed;
use better_web_browser::engine::DisplayItem;
use better_web_browser::renderer_process::{RendererEvent, RendererSession};
use std::time::Duration;

#[test]
fn webgl_textured_pixels_and_api_contracts_cross_the_contained_renderer() {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let session = RendererSession::launch(options()).expect("launch hidden renderer");
    // Keep verification in the drawing task so its first presentation owns the
    // two new bitmaps, rather than checking a later text-only retained update.
    let html = include_str!("../../fixtures/webgl-rendering.html").replace(
        "document.documentElement.setAttribute('data-fixture-ready','true');",
        r#"
        const result = document.getElementById('results');
        if(result.getAttribute('data-passes') !== '18' ||
            result.getAttribute('data-failures') !== '0') throw Error(result.textContent);
        result.textContent += '\nwebgl-passed';
        "#,
    );
    let initial = load_html_document(&session, 379, &html);
    let presentation = completed(&session, initial, "webgl-passed");
    let images = presentation
        .images
        .iter()
        .filter(|image| image.url.starts_with("breeze-internal:canvas:"))
        .collect::<Vec<_>>();
    assert_eq!(images.len(), 2, "native WebGL and Canvas-copy bitmaps");
    for image in &images {
        assert_eq!((image.image.width, image.image.height), (32, 32));
        assert_eq!(image.image.bgra.len(), 32 * 32 * 4);
        assert!(
            image
                .image
                .bgra
                .chunks_exact(4)
                .all(|pixel| pixel[3] == 255)
        );
    }
    assert_eq!(images[0].image.bgra, images[1].image.bgra);
    acknowledge(&session, &presentation);
}

/// Layout has no paint item for a canvas without a bitmap, and drawing changes no style or box.
#[test]
fn a_webgl_canvas_first_drawn_after_layout_appears() {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let session = RendererSession::launch(options()).expect("launch hidden renderer");
    let initial = load_html_document(
        &session,
        380,
        r#"<!doctype html><canvas width=4 height=4></canvas><script>
            setTimeout(() => {
                const gl = document.querySelector('canvas').getContext('webgl2');
                gl.clearColor(0, 1, 0, 1);
                gl.clear(gl.COLOR_BUFFER_BIT);
            }, 10000);
        </script>"#,
    );
    let shows_canvas = |items: &[DisplayItem]| {
        items.iter().any(|item| {
            matches!(item, DisplayItem::Image { url, .. }
                if url.starts_with("breeze-internal:canvas:"))
        })
    };
    assert!(!shows_canvas(&initial.layout.items));
    acknowledge(&session, &initial);
    for _ in 0..12 {
        session
            .advance_time(initial.document, Duration::from_secs(3), 64)
            .unwrap();
        match session.wait_for_event(Duration::from_secs(5)).unwrap() {
            RendererEvent::Presentation(presentation) => {
                let errors = &presentation.runtime.errors;
                assert!(errors.is_empty(), "{errors:?}");
                if shows_canvas(&presentation.layout.items) {
                    return;
                }
                acknowledge(&session, &presentation);
            }
            RendererEvent::RuntimeUpdate(update) => {
                let errors = &update.runtime.errors;
                assert!(errors.is_empty(), "{errors:?}");
            }
            event => panic!("unexpected event awaiting the first drawing: {event:?}"),
        }
    }
    panic!("the canvas drawn after layout was never shown");
}
