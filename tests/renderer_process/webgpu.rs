//! WebGPU inside the hidden AppContainer renderer and its memory limit.
use super::support::*;
use super::webgl::completed_page;
use better_web_browser::engine::DisplayItem;
use better_web_browser::renderer_process::{RendererSession, RendererState};
use std::time::Duration;

#[test]
fn contained_webgpu_computes_renders_and_shuts_down_cleanly() {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let mut session =
        RendererSession::launch(options()).expect("launch hidden contained WebGPU renderer");
    let page = completed_page(&session, include_str!("../webgpu/contained.html"));
    let url = page
        .layout
        .items
        .iter()
        .find_map(|item| match item {
            DisplayItem::Image { url, .. } if url.starts_with("breeze-internal:canvas:") => {
                Some(url)
            }
            _ => None,
        })
        .expect("the WebGPU canvas participates in page presentation");
    let image = page
        .images
        .iter()
        .find(|image| &image.url == url)
        .expect("canvas pixels cross the renderer protocol");
    assert_eq!((image.image.width, image.image.height), (16, 8));
    let green = image
        .image
        .bgra
        .chunks_exact(4)
        .filter(|pixel| *pixel == [0, 255, 0, 255])
        .count();
    assert_eq!(green, 16 * 8, "every pixel uses the computed color");
    session
        .ping(Duration::from_secs(3))
        .expect("the renderer stays responsive");
    assert_eq!(session.snapshot().state, RendererState::Running);
    session.shutdown().expect("clean WebGPU renderer shutdown");
}
