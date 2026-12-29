use super::*;
use std::time::Instant;

/// More commands than one turn admits must wait for the next turn, not stop the page.
#[test]
fn a_burst_of_media_commands_does_not_stop_the_page() {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let mut launch = options();
    launch.enable_media = true;
    let mut session = RendererSession::launch(launch).unwrap();
    let document = better_web_browser::renderer_protocol::DocumentId::new(199).unwrap();
    let html = br#"<!doctype html><video id="movie"></video><script>
        for (let index = 0; index < 200; index++) movie.volume = index / 200;
        setTimeout(() => console.log('still running at:' + movie.volume), 50);
    </script>"#
        .to_vec();
    session
        .load_document(
            document_start(document, html.len()),
            empty_document_state(),
            html,
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut running = false;
    while Instant::now() < deadline && !running {
        let runtime = match session.wait_for_event(Duration::from_secs(3)).unwrap() {
            RendererEvent::Presentation(presentation) => {
                session
                    .acknowledge_presentation(PresentationAcknowledgement {
                        document,
                        revision: presentation.revision,
                        presented: true,
                        controls_applied: true,
                    })
                    .unwrap();
                presentation.runtime
            }
            RendererEvent::RuntimeUpdate(update) => update.runtime,
            RendererEvent::Diagnostic { .. } => continue,
            event => panic!("unexpected event: {event:?}"),
        };
        running |= runtime
            .console
            .iter()
            .any(|line| line.contains("still running at:0.995"));
        run_scheduled_renderer_timer(&session, document, Some(20_000));
    }
    session.shutdown().unwrap();
    assert!(running, "the page stopped after a burst of media commands");
}
