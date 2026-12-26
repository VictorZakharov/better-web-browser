//! Scrolling right after load, while the page's own script is busy.

use super::*;

/// The first scroll event starts the script, so it always runs during the trace.
const PAGE: &str = r#"<!doctype html>
<title>early scroll selector pressure</title>
<style>
  html, body { margin: 0; }
  .row { height: 2px; }
</style>
<main id="rows"></main>
<script>
  document.getElementById('rows').innerHTML = '<div class="row"></div>'.repeat(6000);
  addEventListener('scroll', () => {
    const script = document.createElement('script');
    script.src = '/selector-pressure.js';
    document.head.append(script);
  }, { once: true });
</script>"#;

/// Selector queries that keep the page's thread busy for `SCRIPT_MS`.
const SCRIPT: &str = r#"
const end = performance.now() + 3000;
let matches = 0;
while (performance.now() < end) {
  if (document.querySelector('*')) matches++;
}
console.log('selector queries finished', matches > 0);"#;
const SCRIPT_MS: f64 = 3000.0;

/// Normal frame times depend on what else the computer is doing, so this test does not judge
/// them; the trace's `meets_acceptance` does that in benchmarks. It compares the latest frame
/// with a script of known length instead: scrolling that waits for the page is late by the
/// whole script, far more than a busy computer adds.
#[test]
fn early_scroll_stays_responsive_during_a_long_post_load_script() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback fixture");
    let address = listener.local_addr().expect("read fixture address");
    let server = thread::spawn(move || {
        serve_parallel_fixtures(listener, 2, |request| {
            if request.contains("GET /selector-pressure.js ") {
                FixtureResponse::script(SCRIPT, Duration::ZERO)
            } else {
                FixtureResponse::html(PAGE)
            }
        })
    });
    let artifacts = TestArtifacts::new();
    let url = format!("http://{address}/early-scroll");

    let mut child = hidden_benchmark_with_args(
        &url,
        &artifacts,
        100,
        &[
            "--early-scroll-trace",
            "--window-width",
            "1920",
            "--window-height",
            "1080",
        ],
    );
    let status = wait_for_child(&mut child, Duration::from_secs(30));
    server
        .join()
        .expect("fixture server panicked")
        .expect("fixture server failed");
    assert!(status.success(), "hidden Breeze run failed: {status}");

    let report = fs::read_to_string(&artifacts.json).expect("read benchmark report");
    assert!(
        report.contains("\"javascript_errors\": []"),
        "selector fixture reported JavaScript errors:\n{report}"
    );
    let report_json: serde_json::Value =
        serde_json::from_str(&report).expect("parse benchmark report");
    let samples = report_json["early_scroll_trace"]["samples"]
        .as_array()
        .expect("early-scroll samples");
    let total = |samples: &[serde_json::Value], field: &str| {
        samples
            .iter()
            .map(|sample| sample[field].as_u64().expect(field))
            .sum::<u64>()
    };
    assert_eq!(
        total(samples, "paint_count"),
        375,
        "the hidden trace did not paint every scheduled frame:\n{report}"
    );

    let latest = samples
        .iter()
        .map(|sample| sample["input_to_paint_ms"].as_f64().expect("frame latency"))
        .fold(0.0, f64::max);
    assert!(
        latest < SCRIPT_MS / 2.0,
        "scrolling stopped while the page was busy: a frame was {latest} ms late:\n{report}"
    );

    let script_finished = samples
        .iter()
        .position(|sample| {
            sample["script_ms"]
                .as_f64()
                .is_some_and(|time| time >= SCRIPT_MS * 0.9)
        })
        .unwrap_or_else(|| panic!("the long script did not finish during the trace:\n{report}"));
    // The sample that carries the script's report may include its own style and layout.
    let scrolling_only = &samples[script_finished + 1..];
    assert!(!scrolling_only.is_empty(), "no scrolling after the script");
    for field in ["layout_rebuilds", "full_style_rebuilds"] {
        assert_eq!(
            total(scrolling_only, field),
            0,
            "scrolling alone caused {field}:\n{report}"
        );
    }
}
