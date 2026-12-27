//! Standards fixtures run inside the hidden AppContainer, not a standalone GL process.
use super::support::*;
use better_web_browser::engine::DisplayItem;
use better_web_browser::renderer_process::{RendererEvent, RendererState};
use better_web_browser::renderer_protocol::RendererPresentation;
use std::time::{Duration, Instant};

/// Run a fixture until its title reports `<suite> passed`.
/// The page once its title reports success, with the newest pixels of every
/// image: a presentation carries only images that changed since the last one.
pub(super) fn completed_page(session: &RendererSession, html: &str) -> RendererPresentation {
    let initial = load_scripted_html_document(session, 802, html);
    let document = initial.document;
    assert!(
        initial.runtime.errors.is_empty(),
        "{:?}",
        initial.runtime.errors
    );
    assert!(!initial.title.starts_with("failed:"), "{}", initial.title);
    if initial.title.ends_with(" passed") {
        return initial;
    }
    let mut next = initial.next_timer_micros;
    acknowledge(session, &initial);
    let mut images = initial.images;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        assert!(Instant::now() < deadline, "GPU fixture did not complete");
        session
            .advance_time(
                document,
                Duration::from_micros(next.unwrap_or(0).saturating_add(2_000)),
                64,
            )
            .unwrap();
        match session.wait_for_event(Duration::from_secs(3)).unwrap() {
            RendererEvent::Presentation(mut page) if page.document == document => {
                assert!(page.runtime.errors.is_empty(), "{:?}", page.runtime.errors);
                assert!(!page.title.starts_with("failed:"), "{}", page.title);
                images.retain(|old| page.images.iter().all(|new| new.url != old.url));
                if page.title.ends_with(" passed") {
                    page.images.append(&mut images);
                    return *page;
                }
                images.extend(page.images.iter().cloned());
                next = page.next_timer_micros;
                acknowledge(session, &page);
            }
            RendererEvent::RuntimeUpdate(update) if update.document == document => {
                assert!(
                    update.runtime.errors.is_empty(),
                    "{:?}",
                    update.runtime.errors
                );
                next = update.next_timer_micros;
            }
            RendererEvent::Diagnostic { .. } => {}
            event => panic!("unexpected WebGL lifecycle event: {event:?}"),
        }
    }
}

#[test]
fn native_webgl_restore_instancing_and_canvas_pixels_cross_the_containment_boundary() {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let mut session = RendererSession::launch_graphics(options())
        .expect("launch hidden contained WebGL renderer");
    let page = completed_page(&session, include_str!("../webgl/lifecycle-instancing.html"));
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
        .expect("restored canvas participates in native presentation");
    let image = page
        .images
        .iter()
        .find(|image| &image.url == url)
        .expect("restored native canvas image transported");
    let green = image
        .image
        .bgra
        .chunks_exact(4)
        .filter(|pixel| pixel[0] == 0 && pixel[1] == 255 && pixel[2] == 0 && pixel[3] == 255)
        .count();
    assert!(green >= 16, "actual instanced pixels missing: {green}");
    session
        .ping(Duration::from_secs(3))
        .expect("renderer protocol survived native compilation and context teardown");
    assert_eq!(session.snapshot().state, RendererState::Running);
    session.shutdown().expect("clean WebGL renderer shutdown");
}

#[test]
fn native_webgl_hdr_copies_and_depth_interpolation_survive_appcontainer_transport() {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let mut session =
        RendererSession::launch_graphics(options()).expect("launch hidden texture renderer");
    let page = load_scripted_html_document(
        &session,
        803,
        include_str!("../webgl/texture-depth-hdr.html"),
    );
    assert!(page.runtime.errors.is_empty(), "{:?}", page.runtime.errors);
    assert_eq!(
        page.title, "ready:71",
        "all native pixel assertions must run"
    );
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
        .expect("native depth image participates in contained presentation");
    let image = page
        .images
        .iter()
        .find(|image| &image.url == url)
        .expect("owned native pixels cross the renderer protocol");
    let interpolated = image
        .image
        .bgra
        .chunks_exact(4)
        .filter(|pixel| {
            pixel[..3].iter().all(|value| (127..=129).contains(value)) && pixel[3] == 255
        })
        .count();
    assert!(
        interpolated >= 16,
        "interpolated depth pixels missing: {interpolated}"
    );
    session
        .ping(Duration::from_secs(3))
        .expect("renderer remains responsive after native readbacks");
    assert_eq!(session.snapshot().state, RendererState::Running);
    session
        .shutdown()
        .expect("clean contained texture shutdown");
}

#[test]
fn native_webgl_multiple_outputs_survive_appcontainer_transport() {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let mut session =
        RendererSession::launch_graphics(options()).expect("launch hidden MRT renderer");
    let page = load_scripted_html_document(
        &session,
        804,
        include_str!("../webgl/multiple-render-targets.html"),
    );
    assert!(page.runtime.errors.is_empty(), "{:?}", page.runtime.errors);
    assert_eq!(
        page.title, "ready:28",
        "all four native outputs must be read"
    );
    let image = page
        .images
        .iter()
        .find(|image| image.url.starts_with("breeze-internal:canvas:"))
        .expect("owned default framebuffer pixels cross the containment boundary");
    assert_eq!(image.image.bgra.len(), 8 * 4 * 4);
    assert!(
        image
            .image
            .bgra
            .chunks_exact(4)
            .all(|pixel| pixel == [0, 255, 0, 255])
    );
    session
        .ping(Duration::from_secs(3))
        .expect("MRT renderer remains responsive");
    assert_eq!(session.snapshot().state, RendererState::Running);
    session.shutdown().expect("clean contained MRT shutdown");
}

#[test]
fn native_webgl_compressed_decoding_survives_appcontainer_transport() {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let mut session =
        RendererSession::launch_graphics(options()).expect("launch hidden compressed renderer");
    let page = load_scripted_html_document(
        &session,
        805,
        include_str!("../webgl/compressed-textures.html"),
    );
    assert!(page.runtime.errors.is_empty(), "{:?}", page.runtime.errors);
    assert!(page.title.starts_with("ready:"), "{}", page.title);
    let assertions: usize = page.title.trim_start_matches("ready:").parse().unwrap();
    assert!(
        assertions >= 100,
        "all format and error assertions must execute"
    );
    let image = page
        .images
        .iter()
        .find(|image| image.url.starts_with("breeze-internal:canvas:"))
        .expect("owned decoded pixels");
    assert_eq!(image.image.bgra.len(), 4 * 4 * 4);
    assert!(
        image
            .image
            .bgra
            .chunks_exact(4)
            .all(|pixel| (55..=61).contains(&pixel[0])
                && (54..=60).contains(&pixel[1])
                && pixel[3] == 255)
    );
    session
        .ping(Duration::from_secs(3))
        .expect("compressed renderer remains responsive");
    assert_eq!(session.snapshot().state, RendererState::Running);
    session
        .shutdown()
        .expect("clean contained compressed shutdown");
}

#[test]
fn native_webgl_repeated_storage_keeps_renderer_alive_and_pixels_intact() {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let mut session = RendererSession::launch_graphics(options())
        .expect("launch hidden texture repetition renderer");
    let presentation = load_scripted_html_document(
        &session,
        806,
        include_str!("../webgl/texture-lifetime.html"),
    );
    assert!(
        presentation.title.starts_with("ready:"),
        "{}",
        presentation.title
    );
    assert!(
        presentation.runtime.errors.is_empty(),
        "{:?}",
        presentation.runtime.errors
    );
    let image = presentation
        .images
        .iter()
        .find(|image| image.url.starts_with("breeze-internal:canvas:"))
        .expect("sampled texture crosses renderer containment");
    assert_eq!(image.image.bgra.len(), 4 * 4 * 4);
    assert!(
        image
            .image
            .bgra
            .chunks_exact(4)
            .all(|pixel| pixel == [0, 255, 0, 255])
    );
    session
        .ping(Duration::from_secs(3))
        .expect("renderer responsive after texture repetitions");
    assert_eq!(session.snapshot().state, RendererState::Running);
    session
        .shutdown()
        .expect("clean storage repetition shutdown");
}

#[test]
fn an_inline_xr_session_draws_what_its_viewer_sees() {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let mut session =
        RendererSession::launch_graphics(options()).expect("launch hidden WebXR renderer");
    let page = completed_page(&session, include_str!("../webgl/inline-xr-session.html"));
    assert_eq!(page.title, "18 WebXR checks passed");
    session.shutdown().expect("clean WebXR renderer shutdown");
}
