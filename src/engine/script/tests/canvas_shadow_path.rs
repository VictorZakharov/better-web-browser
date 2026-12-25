use super::*;

const SHADOW_PATH: &str = include_str!("../../../../tests/canvas/shadow-path.js");

#[test]
fn fused_shadow_geometry_equals_filtered_identity_source_layers_in_document_realms() {
    for mode in [
        "source-over",
        "source-in",
        "source-out",
        "source-atop",
        "destination-over",
        "destination-in",
        "destination-out",
        "destination-atop",
        "xor",
        "copy",
        "lighter",
        "multiply",
        "screen",
        "overlay",
        "darken",
        "lighten",
        "color-dodge",
        "color-burn",
        "hard-light",
        "soft-light",
        "difference",
        "exclusion",
        "hue",
        "saturation",
        "color",
        "luminosity",
    ] {
        let (_, outcome) = execute_html(&format!(
            "<script>{SHADOW_PATH}\nif(testShadowPathPainting('{mode}')!==12)throw Error('missing cases');</script>"
        ));
        assert!(outcome.errors.is_empty(), "{mode}: {:?}", outcome.errors);
    }
}

#[test]
fn workers_use_the_same_fused_shadow_path_and_fallback_semantics() {
    let source = format!("{SHADOW_PATH}\npostMessage(testShadowPathPainting('destination-in'));");
    let (runtime, initial) = WorkerRuntime::start(
        "https://example.test/shadow-path.js",
        &source,
        "",
        ScriptKind::Classic,
        std::sync::Arc::new(|url, _| Err(format!("unexpected worker fetch {url}"))),
    );
    assert!(initial.errors.is_empty(), "{:?}", initial.errors);
    assert!(runtime.is_some());
    assert_eq!(initial.messages, ["12"]);
}

#[test]
fn a_gradient_shape_with_a_shadow_equals_its_filtered_identity_source_layer() {
    for kind in ["linear", "radial", "conic"] {
        for mode in ["source-over", "source-in", "copy", "multiply", "lighter"] {
            let (_, outcome) = execute_html(&format!(
                "<script>{SHADOW_PATH}\nif(testShadowPathPainting('{mode}',shadowPathGradient('{kind}'))!==12)throw Error('missing cases');</script>"
            ));
            assert!(
                outcome.errors.is_empty(),
                "{kind} {mode}: {:?}",
                outcome.errors
            );
        }
    }
}

#[test]
fn a_gradient_without_stops_paints_neither_a_shape_nor_a_shadow() {
    let (_, outcome) = execute_html(
        r##"<script>
        const c = new OffscreenCanvas(64, 48).getContext('2d');
        c.shadowColor = '#000'; c.shadowBlur = 3; c.shadowOffsetX = 2;
        c.fillStyle = c.createLinearGradient(0, 0, 60, 40);
        c.beginPath(); c.arc(30, 24, 18, 0, 7); c.fill();
        if (c.getImageData(0, 0, 64, 48).data.some(value => value)) throw Error('painted');
        </script>"##,
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
}
